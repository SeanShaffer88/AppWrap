using System.Text.Json;
using AppWrap.Build;
using AppWrap.Build.Audit;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.TestHarness;
using Context = AppWrap.Build.Audit.PortabilizationService.PrivateRunContext;
using ActionKind = AppWrap.Build.Audit.PortabilizationService.PrivateRunAction;

/// <summary>Original coordinator receipt fixtures; no native/provider execution or qualification.</summary>
internal static class PortabilizationRunReceiptChecks
{
    private const string EvidenceFailure = "AppWrap.RequiredPrivateRunReceipt";
    private sealed class UnwritableDataException : Exception
    { public override System.Collections.IDictionary Data => throw new NotSupportedException("Original fixture exception disallows annotations."); }
    public static async Task RunAsync(string evidence, Action<string, bool> check)
    {
        var root = Path.Combine(evidence, "private-run-receipts-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        string Area(string name) { var path = Path.Combine(root, name); Directory.CreateDirectory(path); return path; }
        static string FileFor(string directory, string id) => Path.Combine(directory, id + ".outcome.private.json");
        static JsonDocument Read(string directory, string id) => JsonDocument.Parse(File.ReadAllBytes(FileFor(directory, id)));
        static Exception? Require(PortabilizationService.PrivateRunAttempt attempt, SandboxRunOutcome outcome)
        { try { attempt.Require(outcome, "controlled fixture action"); return null; } catch (Exception error) { return error; } }
        static string Category(Exception? error) => error == null ? "Accepted" : error.GetType().Name == "NeedsInput"
            ? (string?)error.GetType().GetProperty("Code", System.Reflection.BindingFlags.Instance | System.Reflection.BindingFlags.NonPublic)?.GetValue(error) ?? "MissingCode" : error.GetType().Name;
        static async Task<Exception?> Failure(Func<Task> operation)
        { try { await operation(); return null; } catch (Exception error) { return error; } }

        var accepted = new SandboxRunOutcome(0, false, TimeSpan.FromTicks(1234567)) { CapturedOutput = "private fixture output" };
        var normalDirectory = Area("returned"); var context = new Context(normalDirectory);
        var first = context.Next(PortabilizationStage.Installing, ActionKind.Installation);
        bool invoked = false;
        var returned = await first.RunAsync(_ => { invoked = true; return Task.FromResult(accepted); }, default);
        using (var document = Read(normalDirectory, first.Id))
        {
            var receipt = document.RootElement; var outcome = receipt.GetProperty("Outcome");
            check("private returned receipt is durable before assurance and preserves the exact observed object",
                invoked && ReferenceEquals(returned, accepted) && receipt.GetProperty("Completion").GetString() == "Returned"
                && receipt.GetProperty("RunId").GetString() == first.Id && receipt.GetProperty("Phase").GetString() == "Installing"
                && receipt.GetProperty("Action").GetString() == "Installation" && outcome.GetProperty("DurationTicks").GetInt64() == accepted.Duration.Ticks
                && outcome.GetProperty("ExitCode").GetInt32() == 0 && !outcome.GetProperty("TimedOut").GetBoolean()
                && outcome.GetProperty("LifetimeComplete").GetBoolean() && !outcome.GetProperty("ForcedTermination").GetBoolean());
        }
        check("accepted run assurance retains its original result", Require(first, returned) == null);
        bool secondInvocation = false;
        var reused = await Failure(async () => { await first.RunAsync(_ => { secondInvocation = true; return Task.FromResult(accepted); }, default); });
        check("one receipt attempt cannot execute a provider twice", reused is InvalidOperationException && !secondInvocation);

        var cases = new (string Name, SandboxRunOutcome Outcome, string Category)[]
        {
            ("forced only", new(0, false, TimeSpan.Zero) { ForcedTermination = true }, "IncompleteCapture"),
            ("lifetime only", new(0, false, TimeSpan.Zero, false), "IncompleteCapture"),
            ("forced and timeout", new(null, true, TimeSpan.Zero, false) { ForcedTermination = true }, "IncompleteCapture"),
            ("timeout with completed lifetime", new(null, true, TimeSpan.Zero), "IsolatedInteractionRequired"),
            ("null exit", new(null, false, TimeSpan.Zero), "IsolatedCommandFailed"),
            ("nonzero exit", new(9, false, TimeSpan.Zero), "IsolatedCommandFailed"),
            ("reboot precedes forced and timeout", new(3010, true, TimeSpan.Zero, false) { ForcedTermination = true }, "RebootRequired"),
            ("immediate reboot", new(1641, false, TimeSpan.Zero), "RebootRequired")
        };
        foreach (var item in cases)
        {
            const string privateText = "PRIVATE-ONLY-RECEIPT-FIXTURE";
            var observed = item.Outcome with { CapturedOutput = privateText, CoverageIssues = new[] { new CoverageIssue(privateText, privateText, privateText) } };
            var attempt = context.Next(PortabilizationStage.Exercising, ActionKind.FirstExercise);
            var actual = await attempt.RunAsync(_ => Task.FromResult(observed), default);
            var error = Require(attempt, actual);
            using var document = Read(normalDirectory, attempt.Id);
            var stored = document.RootElement.GetProperty("Outcome");
            check("returned failure retains typed facts before assurance: " + item.Name, ReferenceEquals(actual, observed)
                && Category(error) == item.Category && stored.GetProperty("LifetimeComplete").GetBoolean() == observed.LifetimeComplete
                && stored.GetProperty("ForcedTermination").GetBoolean() == observed.ForcedTermination
                && stored.GetProperty("TimedOut").GetBoolean() == observed.TimedOut
                && (observed.ExitCode == null ? stored.GetProperty("ExitCode").ValueKind == JsonValueKind.Null : stored.GetProperty("ExitCode").GetInt32() == observed.ExitCode));
            check("ordinary assurance reports flags and receipt without private output or coverage: " + item.Name,
                error != null && error.Message.Contains(attempt.Id, StringComparison.Ordinal)
                && error.Message.Contains("ForcedTermination=", StringComparison.Ordinal) && !error.Message.Contains(privateText, StringComparison.Ordinal));
        }

        var cancellation = new CancellationTokenSource(); cancellation.Cancel();
        var originalFault = new InvalidDataException("private provider fixture failure");
        var originalCancel = new OperationCanceledException("private cancellation fixture", null, cancellation.Token);
        foreach (var original in new Exception[] { originalFault, originalCancel })
        {
            var cleanup = new CleanupOutcome("Retained", new[] { "owned fixture recovery" }, new[] { "fixture cleanup uncertainty" });
            OperationCleanup.Attach(original, cleanup);
            var attempt = context.Next(PortabilizationStage.Validating, ActionKind.ValidationTool);
            var error = await Failure(async () => { await attempt.RunAsync(_ => Task.FromException<SandboxRunOutcome>(original), cancellation.Token); });
            using var document = Read(normalDirectory, attempt.Id);
            var receipt = document.RootElement;
            check("provider fault/cancellation identity and attached cleanup survive private evidence", ReferenceEquals(error, original)
                && ReferenceEquals(OperationCleanup.GetOutcome(error!), cleanup) && receipt.GetProperty("Outcome").ValueKind == JsonValueKind.Null
                && receipt.GetProperty("Completion").GetString() == (original is OperationCanceledException ? "Cancelled" : "Faulted")
                && !File.ReadAllText(FileFor(normalDirectory, attempt.Id)).Contains(original.Message, StringComparison.Ordinal)
                && (error is not OperationCanceledException cancelled || cancelled.CancellationToken == cancellation.Token));
        }
        var afterCancellation = context.Next(PortabilizationStage.Validating, ActionKind.ValidationLaunch);
        var after = await afterCancellation.RunAsync(_ => Task.FromResult(accepted), cancellation.Token);
        check("already returned outcome is recorded even if caller token is cancelled", ReferenceEquals(after, accepted)
            && File.Exists(FileFor(normalDirectory, afterCancellation.Id)));
        cancellation.Dispose();

        foreach (var failureCase in new[] { false, true })
        {
            var directory = Area("collision-" + failureCase); var attempt = new Context(directory).Next(PortabilizationStage.Installing, ActionKind.Installation);
            var path = FileFor(directory, attempt.Id); File.WriteAllText(path, "original retained evidence");
            var observed = failureCase ? new SandboxRunOutcome(7, false, TimeSpan.Zero, false) : accepted;
            var error = await Failure(async () => { await attempt.RunAsync(_ => Task.FromResult(observed), default); });
            check("required receipt collision never overwrites evidence and preserves known failure precedence: " + failureCase,
                error != null && Category(error) == (failureCase ? "IncompleteCapture" : "RequiredRunEvidenceException")
                && Equals(error.Data[EvidenceFailure], attempt.Id) && File.ReadAllText(path) == "original retained evidence");
        }
        var faultDirectory = Area("fault-collision"); var faultAttempt = new Context(faultDirectory).Next(PortabilizationStage.Validating, ActionKind.ValidationTool);
        File.WriteAllText(FileFor(faultDirectory, faultAttempt.Id), "preexisting fault evidence");
        var fault = new IOException("private source fault"); var faultCleanup = new CleanupOutcome("Retained", new[] { "owned recovery" }, Array.Empty<string>()); OperationCleanup.Attach(fault, faultCleanup);
        var failedWrite = await Failure(async () => { await faultAttempt.RunAsync(_ => Task.FromException<SandboxRunOutcome>(fault), default); });
        check("secondary receipt write failure never replaces provider exception or cleanup", ReferenceEquals(failedWrite, fault)
            && Equals(fault.Data[EvidenceFailure], faultAttempt.Id) && ReferenceEquals(OperationCleanup.GetOutcome(fault), faultCleanup));
        var copyDirectory = Area("copy-collision"); var copyAttempt = new Context(copyDirectory).Next(PortabilizationStage.Validating, ActionKind.ValidationCopy);
        File.WriteAllText(FileFor(copyDirectory, copyAttempt.Id), "original copy evidence");
        var copyReceiptFailure = await Failure(async () => { await copyAttempt.RunAsync(_ => Task.FromResult(new SandboxRunOutcome(1, false, TimeSpan.Zero)), default); });
        check("accepted robocopy exit one with missing required evidence is incomplete evidence rather than a failed copy",
            Category(copyReceiptFailure) == "RequiredRunEvidenceException" && Equals(copyReceiptFailure!.Data[EvidenceFailure], copyAttempt.Id)
            && File.ReadAllText(FileFor(copyDirectory, copyAttempt.Id)) == "original copy evidence");
        var immutableDirectory = Area("unwritable-exception-data"); var immutableContext = new Context(immutableDirectory);
        var immutableAttempt = immutableContext.Next(PortabilizationStage.Extracting, ActionKind.UnknownExtraction);
        File.WriteAllText(FileFor(immutableDirectory, immutableAttempt.Id), "original unannotated evidence");
        var unannotatable = new UnwritableDataException();
        var immutableFailure = await Failure(async () => { await immutableAttempt.RunAsync(_ => Task.FromException<SandboxRunOutcome>(unannotatable), default); });
        check("failed required evidence remains authoritative when the original exception rejects annotations",
            ReferenceEquals(immutableFailure, unannotatable) && immutableContext.EvidenceFailed
            && File.ReadAllText(FileFor(immutableDirectory, immutableAttempt.Id)) == "original unannotated evidence");

        var boundedDirectory = Area("bounded"); var boundedContext = new Context(boundedDirectory);
        var boundary = boundedContext.Next(PortabilizationStage.Exercising, ActionKind.SecondExercise);
        var text = new string('x', 16383) + char.ConvertFromUtf32(0x1F642);
        await boundary.RunAsync(_ => Task.FromResult(accepted with { CapturedOutput = text }), default);
        using (var document = Read(boundedDirectory, boundary.Id))
        {
            var outcome = document.RootElement.GetProperty("Outcome"); var stored = outcome.GetProperty("CapturedOutput").GetString()!;
            check("bounded private output never splits a UTF16 surrogate pair and reports original units", stored.Length == 16383
                && outcome.GetProperty("CapturedOutputTruncated").GetBoolean() && outcome.GetProperty("CapturedOutputOriginalUnits").GetInt32() == text.Length);
        }
        var many = boundedContext.Next(PortabilizationStage.Exercising, ActionKind.FirstExercise);
        var control = new string('\u0001', 2200);
        var issues = Enumerable.Range(0, 140).Select(_ => new CoverageIssue(control, control, control)).ToArray();
        await many.RunAsync(_ => Task.FromResult(accepted with { CapturedOutput = new string('\u0002', 20000), CoverageIssues = issues }), default);
        using (var document = Read(boundedDirectory, many.Id))
        {
            var outcome = document.RootElement.GetProperty("Outcome"); var entries = outcome.GetProperty("CoverageIssues");
            long units = outcome.GetProperty("CapturedOutput").GetString()!.Length;
            foreach (var entry in entries.EnumerateArray())
            {
                units += entry.GetProperty("Area").GetString()!.Length + entry.GetProperty("Target").GetString()!.Length + entry.GetProperty("Reason").GetString()!.Length;
                check("private coverage retains per-field limits and original lengths despite aggregate truncation",
                    entry.GetProperty("Area").GetString()!.Length <= 128 && entry.GetProperty("Target").GetString()!.Length <= 1024
                    && entry.GetProperty("Reason").GetString()!.Length <= 1024 && entry.GetProperty("FieldsTruncated").GetBoolean()
                    && entry.GetProperty("AreaOriginalUnits").GetInt32() == control.Length && entry.GetProperty("TargetOriginalUnits").GetInt32() == control.Length
                    && entry.GetProperty("ReasonOriginalUnits").GetInt32() == control.Length);
            }
            check("control-heavy private evidence obeys aggregate content and escaped-byte bounds", units <= 60000
                && new FileInfo(FileFor(boundedDirectory, many.Id)).Length <= 512 * 1024 && entries.GetArrayLength() <= 128
                && outcome.GetProperty("CoverageOriginalCount").GetInt32() == 140 && outcome.GetProperty("CoverageEntriesTruncated").GetBoolean());
        }
        var applications = boundedContext.Next(PortabilizationStage.Validating, ActionKind.NativeExercise);
        await applications.RunAsync(_ => Task.FromResult(accepted with { CapturedOutput = "", AutoLaunchedApplications = Enumerable.Range(0, 140).Select(i => "owned-fixture-" + i).ToArray() }), default);
        using (var document = Read(boundedDirectory, applications.Id))
        {
            var outcome = document.RootElement.GetProperty("Outcome");
            check("private auto-launched observations retain bounded entries and original count", outcome.GetProperty("AutoLaunchedApplications").GetArrayLength() == 128
                && outcome.GetProperty("AutoLaunchedOriginalCount").GetInt32() == 140 && outcome.GetProperty("AutoLaunchedEntriesTruncated").GetBoolean());
        }
        var longApplication = boundedContext.Next(PortabilizationStage.Validating, ActionKind.NativeExercise);
        await longApplication.RunAsync(_ => Task.FromResult(accepted with { AutoLaunchedApplications = new[] { new string('p', 1500) } }), default);
        using (var document = Read(boundedDirectory, longApplication.Id))
        {
            var entry = document.RootElement.GetProperty("Outcome").GetProperty("AutoLaunchedApplications")[0];
            check("private observed application paths retain bounded text and explicit original length",
                entry.GetProperty("Text").GetString()!.Length == 1024 && entry.GetProperty("OriginalUnits").GetInt32() == 1500 && entry.GetProperty("Truncated").GetBoolean());
        }
        var sequenceDirectory = Area("sequence"); var sequence = new Context(sequenceDirectory); var ids = new HashSet<string>(StringComparer.Ordinal);
        int number = 0;
        foreach (var action in Enum.GetValues<ActionKind>())
        {
            var attempt = sequence.Next(PortabilizationStage.Validating, action); number++;
            await attempt.RunAsync(_ => Task.FromResult(accepted), default);
            check("one conversion correlates every action through stable unique sequential receipt IDs: " + action,
                ids.Add(attempt.Id) && attempt.Id == $"run-{number:D6}-{action}" && File.Exists(FileFor(sequenceDirectory, attempt.Id)));
        }
        await FailedValidationCheckpointCases(root, check, Category);
    }

    private static async Task FailedValidationCheckpointCases(string root, Action<string, bool> check, Func<Exception?, string> category)
    {
        foreach (var scenario in new[] { "returned-failure", "capture-fault", "capture-cancel", "export-hash", "foreign-receipt", "partial-checkpoint", "caller-cancelled", "healthy" })
        {
            var area = Path.Combine(root, "failed-validation-" + scenario); Directory.CreateDirectory(area);
            var evidence = Path.Combine(area, "evidence"); Directory.CreateDirectory(evidence);
            var box = Path.Combine(area, "owned-box"); Directory.CreateDirectory(box);
            var package = Path.Combine(area, "package");
            var source = Path.Combine(box, "journal.ini"); var content = System.Text.Encoding.UTF8.GetBytes("[OriginalFixture]\nState=Prepared\n");
            await File.WriteAllBytesAsync(source, content);
            var outsideSource = Path.Combine(box, "application.bin"); await File.WriteAllBytesAsync(outsideSource, new byte[] { 1, 2, 3 });
            var digest = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(content));
            var lease = new SandboxCaptureLease(Guid.NewGuid(), "AW_" + Guid.NewGuid().ToString("N")[..29],
                new(box, @"\Registry\User\OwnedFixture", @"\Sandbox\OwnedFixture"));
            var files = new[]
            {
                new SandboxCapturedFile(source, "journal.ini", Path.Combine(package, "Data", "journal.ini"), scenario == "export-hash" ? new string('0', 64) : digest, content.Length),
                new SandboxCapturedFile(outsideSource, "application.bin", Path.Combine(package, "App", "application.bin"), Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(new byte[] { 1, 2, 3 })), 3)
            };
            var snapshot = new SandboxCaptureCheckpoint(scenario == "foreign-receipt" ? Guid.NewGuid() : lease.LeaseId,
                lease.BoxName, lease.Roots, PortabilizationStage.Validating, DateTimeOffset.UtcNow, files, [],
                scenario == "partial-checkpoint" ? new[] { new CoverageIssue("Registry", "owned fixture", "Explicit fixture incompleteness") } : [], scenario != "partial-checkpoint");
            var fake = new ValidationCaptureFake(snapshot);
            if (scenario == "capture-fault") fake.Fault = new IOException("PRIVATE fixture capture failure");
            if (scenario == "capture-cancel") fake.Fault = new OperationCanceledException("PRIVATE fixture capture cancellation", null, new CancellationToken(true));
            var context = new Context(evidence); var attempt = context.Next(PortabilizationStage.Validating, ActionKind.ValidationLaunch);
            var outcome = new SandboxRunOutcome(scenario == "healthy" ? 0 : 2, false, TimeSpan.FromMilliseconds(12));
            await attempt.RunAsync(_ => Task.FromResult(outcome), default);
            var outcomeFile = Path.Combine(evidence, attempt.Id + ".outcome.private.json");
            fake.BeforeCapture = () => { if (!File.Exists(outcomeFile)) throw new InvalidDataException("Returned run receipt must already be durable."); };
            using var caller = new CancellationTokenSource(); if (scenario == "caller-cancelled") caller.Cancel();
            SandboxCaptureCheckpoint? returned = null; Exception? rejection = null;
            try
            {
                returned = await PortabilizationService.ValidationCheckpointAfterRunAsync(fake, lease, attempt, outcome, evidence,
                    "validation-first", package, new PortabilizationLimits(), caller.Token);
            }
            catch (Exception error) { rejection = error; }
            var failedCheckpoint = Path.Combine(evidence, "validation-first-failed-outcome.private.json");
            var failedData = Path.Combine(evidence, "validation-first-failed-outcome.private-data");
            var diagnostic = Path.Combine(evidence, "validation-first-failed-outcome-diagnostic.private.json");
            check("failure-state evidence helper never executes, adopts, restores or closes an adapter: " + scenario,
                fake.OpenCalls == 0 && fake.RunCalls == 0 && fake.CloseCalls == 0);
            if (scenario == "healthy")
            {
                check("healthy validation retains its one existing checkpoint and exact snapshot reference", rejection == null && ReferenceEquals(returned, snapshot)
                    && fake.CaptureCalls == 1 && File.Exists(Path.Combine(evidence, "validation-first.private.json"))
                    && !File.Exists(failedCheckpoint) && !Directory.Exists(failedData) && !File.Exists(diagnostic));
                continue;
            }
            check("diagnostic capture or export never replaces the original returned run rejection: " + scenario,
                category(rejection) == "IsolatedCommandFailed" && rejection!.Message.Contains(attempt.Id, StringComparison.Ordinal)
                && rejection.Message.Contains("ExitCode=2", StringComparison.Ordinal) && !rejection.Message.Contains("PRIVATE", StringComparison.Ordinal));
            if (scenario == "caller-cancelled")
            {
                using var json = JsonDocument.Parse(File.ReadAllBytes(diagnostic));
                check("an already cancelled caller skips capture and records why without extending shutdown", fake.CaptureCalls == 0
                    && json.RootElement.GetProperty("Status").GetString() == "SkippedCallerCancellation" && !File.Exists(failedCheckpoint) && !Directory.Exists(failedData));
                continue;
            }
            check("failed-run diagnostic capture uses one cancellable bounded operation on the same lease: " + scenario,
                fake.CaptureCalls == 1 && ReferenceEquals(fake.CapturedLease, lease) && fake.CapturedToken.CanBeCanceled);
            if (scenario is "returned-failure" or "partial-checkpoint")
            {
                using var json = JsonDocument.Parse(File.ReadAllBytes(failedCheckpoint));
                check("failed validation checkpoint is private and preserves incomplete state without assurance: " + scenario,
                    json.RootElement.GetProperty("LeaseId").GetGuid() == lease.LeaseId
                    && json.RootElement.GetProperty("Quiescent").GetBoolean() == snapshot.Quiescent && returned == null);
                if (scenario == "returned-failure")
                    check("failed validation retains original Data bytes only, not application or unrelated source files",
                        File.ReadAllBytes(Path.Combine(failedData, "journal.ini")).SequenceEqual(content)
                        && Directory.GetFiles(failedData, "*", SearchOption.AllDirectories).Length == 1);
            }
            else
            {
                using var json = JsonDocument.Parse(File.ReadAllBytes(diagnostic));
                check("capture, cancellation, foreign receipt and export failures produce controlled private diagnostic facts: " + scenario,
                    json.RootElement.GetProperty("Status").GetString() == "Failed" && json.RootElement.GetProperty("ErrorType").GetString()?.Length > 0);
                if (scenario == "export-hash") check("export identity failure does not erase its already-written private checkpoint", File.Exists(failedCheckpoint));
                if (scenario == "foreign-receipt") check("foreign checkpoint identity is never persisted as owned evidence", !File.Exists(failedCheckpoint));
            }
        }
    }

    private sealed class ValidationCaptureFake(SandboxCaptureCheckpoint snapshot) : ISandboxCaptureProvider
    {
        internal int OpenCalls, RunCalls, CloseCalls, CaptureCalls;
        internal Exception? Fault;
        internal Action? BeforeCapture;
        internal SandboxCaptureLease? CapturedLease;
        internal CancellationToken CapturedToken;
        public bool IsAvailable => true;
        public SandboxCaptureReadiness InspectCapture() => new(true, "Explicit inert fixture; no native qualification", []);
        public Task<SandboxCaptureCheckpoint> CaptureAsync(SandboxCaptureLease lease, PortabilizationStage stage, CancellationToken token)
        {
            CaptureCalls++; CapturedLease = lease; CapturedToken = token; BeforeCapture?.Invoke();
            return Fault == null ? Task.FromResult(snapshot) : Task.FromException<SandboxCaptureCheckpoint>(Fault);
        }
        public Task<SandboxCaptureLease> OpenCaptureAsync(SandboxieBoxSpec spec, PortabilizationLimits limits, CancellationToken token)
        { OpenCalls++; throw new InvalidOperationException("Fixture helper must not open a box."); }
        public Task<SandboxRunOutcome> RunCapturedAsync(SandboxCaptureLease lease, string executable, IReadOnlyList<string> arguments,
            IReadOnlyDictionary<string, string> environment, TimeSpan timeout, CancellationToken token, SandboxCaptureRunPurpose purpose = SandboxCaptureRunPurpose.Installer)
        { RunCalls++; throw new InvalidOperationException("Fixture helper must not execute a payload."); }
        public Task<SandboxRunOutcome> RunAsync(SandboxieBoxSpec spec, string executable, IReadOnlyList<string> arguments, TimeSpan timeout, CancellationToken token)
        { RunCalls++; throw new InvalidOperationException("Fixture helper must not execute a legacy or host route."); }
        public Task<CleanupOutcome> CloseCaptureAsync(SandboxCaptureLease lease, CancellationToken token)
        { CloseCalls++; throw new InvalidOperationException("Fixture helper must not close its caller's lease."); }
        public IReadOnlyList<string> HarvestFiles(SandboxieBoxSpec spec) => throw new InvalidOperationException("Fixture helper must not harvest unrelated files.");
        public RegistrySnapshot CaptureBoxRegistry(SandboxieBoxSpec spec, CancellationToken token) => throw new InvalidOperationException("Fixture helper must not snapshot a host registry.");
    }
}

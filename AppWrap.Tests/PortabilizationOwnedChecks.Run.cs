using System.Diagnostics;
using System.Globalization;
using System.Runtime.ExceptionServices;
using System.Text;
using System.Text.Json;
using AppWrap.Build;
using AppWrap.Build.Audit;
using AppWrap.Build.Pipeline;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.PortableProfiles;
using AppWrap.Core.TestHarness;

internal static partial class PortabilizationOwnedChecks
{
    internal static async Task RunAsync(string preparedPath, string reviewedSha256, bool trustedOwned, CancellationToken token = default)
    {
        var prepared = VerifyPreparedExecution(preparedPath, reviewedSha256, trustedOwned);
        var cfg = prepared.Configuration;
        WriteNew(Path.Combine(cfg.PreparedRoot, "execution.claim"), cfg.Owner + "\n" + reviewedSha256);
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(token); deadline.CancelAfter(TimeSpan.FromMinutes(60));
        await RunClaimedCases(prepared.Cases.Select(scenario => new OwnedScenarioIdentity(scenario.Id, scenario.Variant, scenario.Fault)).ToArray(),
            (index, caseToken) => RunCase(cfg, prepared.Cases[index], caseToken),
            summary => WriteNew(Path.Combine(cfg.PreparedRoot, "owned-results.private.json"), JsonSerializer.Serialize(summary, OwnedJson)), deadline.Token).ConfigureAwait(false);
    }

    internal static async Task RunRemaining17Async(string preparedPath, string reviewedSha256, bool trustedOwned, CancellationToken token = default)
    {
        var prepared = VerifyPreparedExecution(preparedPath, reviewedSha256, trustedOwned);
        var cfg = prepared.Configuration;
        WriteNew(Path.Combine(cfg.PreparedRoot, "execution.claim"), "remaining17\n" + cfg.Owner + "\n" + reviewedSha256);
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(token); deadline.CancelAfter(TimeSpan.FromMinutes(60));
        await RunClaimedRemaining17(prepared.Cases.Skip(14).Select(scenario => new OwnedScenarioIdentity(scenario.Id, scenario.Variant, scenario.Fault)).ToArray(),
            (index, caseToken) => RunCase(cfg, prepared.Cases[index + 14], caseToken),
            summary => WriteNew(Path.Combine(cfg.PreparedRoot, "owned-results.private.json"), JsonSerializer.Serialize(summary, OwnedJson)), deadline.Token).ConfigureAwait(false);
    }

    internal static async Task RunParents2Async(string preparedPath, string reviewedSha256, bool trustedOwned, CancellationToken token = default)
    {
        var prepared = VerifyPreparedExecution(preparedPath, reviewedSha256, trustedOwned);
        var cfg = prepared.Configuration;
        WriteNew(Path.Combine(cfg.PreparedRoot, "execution.claim"), "parents2\n" + cfg.Owner + "\n" + reviewedSha256);
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(token); deadline.CancelAfter(TimeSpan.FromMinutes(60));
        await RunClaimedParents2(prepared.Cases.Skip(29).Select(scenario => new OwnedScenarioIdentity(scenario.Id, scenario.Variant, scenario.Fault)).ToArray(),
            (index, caseToken) => RunCase(cfg, prepared.Cases[index + 29], caseToken),
            summary => WriteNew(Path.Combine(cfg.PreparedRoot, "owned-results.private.json"), JsonSerializer.Serialize(summary, OwnedJson)), deadline.Token).ConfigureAwait(false);
    }

    internal static async Task RunParents1Async(string preparedPath, string reviewedSha256, bool trustedOwned, CancellationToken token = default)
    {
        var prepared = VerifyPreparedExecution(preparedPath, reviewedSha256, trustedOwned);
        var cfg = prepared.Configuration;
        WriteNew(Path.Combine(cfg.PreparedRoot, "execution.claim"), "parents1\n" + cfg.Owner + "\n" + reviewedSha256);
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(token); deadline.CancelAfter(TimeSpan.FromMinutes(60));
        var scenario = prepared.Cases[30];
        await RunClaimedParents1([new(scenario.Id, scenario.Variant, scenario.Fault)],
            (_, caseToken) => RunCase(cfg, scenario, caseToken),
            summary => WriteNew(Path.Combine(cfg.PreparedRoot, "owned-results.private.json"), JsonSerializer.Serialize(summary, OwnedJson)), deadline.Token).ConfigureAwait(false);
    }

    private static PreparedOwned VerifyPreparedExecution(string preparedPath, string reviewedSha256, bool trustedOwned)
    {
        var prepared = ReadReviewed<PreparedOwned>(preparedPath, reviewedSha256, trustedOwned);
        var cfg = prepared.Configuration; ValidateConfiguration(cfg); VerifyAssemblies(cfg); VerifySystemTools(cfg);
        if (prepared.SchemaVersion != 1 || prepared.Cases.Length != 31 || Path.GetFullPath(preparedPath) != Path.Combine(cfg.PreparedRoot, "prepared.json"))
            throw new UserInputException("Use the exact complete reviewed owned preparation manifest.");
        foreach (var member in prepared.Files)
        {
            var bytes = ReadBounded(Within(cfg.PreparedRoot, member.Path), 64 * 1024 * 1024);
            if (bytes.LongLength != member.Bytes || Hash(bytes) != member.Sha256) throw new IOException("Prepared qualification input changed before execution.");
        }
        var actualMembers = Enumerate(cfg.PreparedRoot).Select(path => Path.GetRelativePath(cfg.PreparedRoot, path).Replace('\\', '/'))
            .Where(path => path != "prepared.json").ToHashSet(StringComparer.OrdinalIgnoreCase);
        if (!actualMembers.SetEquals(prepared.Files.Select(file => file.Path))) throw new IOException("Prepared owned tree membership changed.");
        RequireCompleteCases(prepared);
        return prepared;
    }

    internal sealed record OwnedScenarioIdentity(string Id, string Variant, string Fault);

    internal static Task RunClaimedCases(IReadOnlyList<OwnedScenarioIdentity> scenarios,
        Func<int, CancellationToken, Task<object>> runCase, Action<object> writeSummary, CancellationToken token)
    {
        if (scenarios.Count != 31 || scenarios.Select(scenario => scenario.Id).Distinct(StringComparer.Ordinal).Count() != 31)
            throw new UserInputException("The claimed owned run requires all 31 distinct fixed case identities.");
        return RunClaimedCore(scenarios, runCase, writeSummary, token);
    }

    internal static Task RunClaimedRemaining17(IReadOnlyList<OwnedScenarioIdentity> scenarios,
        Func<int, CancellationToken, Task<object>> runCase, Action<object> writeSummary, CancellationToken token)
    {
        if (scenarios.Count != 17 || !scenarios.Select(scenario => scenario.Id).SequenceEqual(Enumerable.Range(15, 17).Select(index => "c" + index.ToString("D2")), StringComparer.Ordinal))
            throw new UserInputException("Only the fixed remaining c15 through c31 scope is supported.");
        return RunClaimedCore(scenarios, runCase, writeSummary, token);
    }

    internal static Task RunClaimedParents2(IReadOnlyList<OwnedScenarioIdentity> scenarios,
        Func<int, CancellationToken, Task<object>> runCase, Action<object> writeSummary, CancellationToken token)
    {
        if (scenarios.Count != 2 || scenarios[0] != new OwnedScenarioIdentity("c30", "Parents", "ParentsAbsent")
            || scenarios[1] != new OwnedScenarioIdentity("c31", "Parents", "ParentsPresent"))
            throw new UserInputException("Only the fixed c30 and c31 parent ownership scope is supported.");
        return RunClaimedCore(scenarios, runCase, writeSummary, token);
    }

    internal static Task RunClaimedParents1(IReadOnlyList<OwnedScenarioIdentity> scenarios,
        Func<int, CancellationToken, Task<object>> runCase, Action<object> writeSummary, CancellationToken token)
    {
        if (scenarios.Count != 1 || scenarios[0] != new OwnedScenarioIdentity("c31", "Parents", "ParentsPresent"))
            throw new UserInputException("Only the fixed c31 preexisting parent ownership scope is supported.");
        return RunClaimedCore(scenarios, runCase, writeSummary, token);
    }

    private static async Task RunClaimedCore(IReadOnlyList<OwnedScenarioIdentity> scenarios,
        Func<int, CancellationToken, Task<object>> runCase, Action<object> writeSummary, CancellationToken token)
    {
        int expected = scenarios.Count;
        var results = scenarios.Select(scenario => (object)new { scenario.Id, scenario.Variant, scenario.Fault, status = "NotRun", state = "NotRun" }).ToArray();
        int attempted = 0, completed = 0, failures = 0, cancelled = 0, activeIndex = -1;
        Exception? primary = null;
        try
        {
            for (int index = 0; index < scenarios.Count; index++)
            {
                token.ThrowIfCancellationRequested();
                activeIndex = index; attempted++;
                var outcome = await runCase(index, token).ConfigureAwait(false);
                var fields = JsonSerializer.SerializeToElement(outcome, OwnedJson).EnumerateObject()
                    .ToDictionary(property => property.Name, property => (object?)property.Value.Clone(), StringComparer.Ordinal);
                fields["id"] = scenarios[index].Id; fields["variant"] = scenarios[index].Variant; fields["fault"] = scenarios[index].Fault; fields["state"] = "Passed";
                results[index] = fields; completed++; activeIndex = -1;
            }
        }
        catch (Exception error)
        {
            primary = error;
            if (activeIndex >= 0)
            {
                var scenario = scenarios[activeIndex];
                if (error is OperationCanceledException) cancelled++; else failures++;
                results[activeIndex] = new { scenario.Id, scenario.Variant, scenario.Fault,
                    status = error is OperationCanceledException ? "Cancelled" : "FailedOrIncomplete",
                    state = error is OperationCanceledException ? "Cancelled" : "FailedOrIncomplete", error = error.ToString(),
                    cleanup = error.Data["OwnedQualification.Cleanup"], cleanupError = error.Data["OwnedQualification.CleanupError"], activeRunStop = error.Data["OwnedQualification.ActiveRunStop"],
                    checkpointWriteError = error.Data["OwnedQualification.CheckpointWriteError"], outcomeWriteError = error.Data["OwnedQualification.OutcomeWriteError"],
                    caseEvents = error.Data["OwnedQualification.Events"], eventsWriteError = error.Data["OwnedQualification.EventsWriteError"],
                    refusalTraceError = error.Data["OwnedQualification.RefusalTraceError"] };
                try { Console.WriteLine("FAIL owned recovery " + scenario.Id + " " + scenario.Fault); }
                catch (Exception) { /* Best-effort diagnostic must not mask the primary failure or cancellation. */ }
            }
            throw; // Same primary exception, stack, cancellation instance/token and joined per-case cleanup evidence.
        }
        finally
        {
            var summary = new { schemaVersion = 1,
                status = primary is OperationCanceledException ? "Cancelled" : primary == null && completed == expected ? (expected == 31 ? "PassedDeclaredOwnedScenarios" : expected == 2 ? "PassedParentOwnershipScenarios" : expected == 1 ? "PassedPreexistingParentOwnershipScenario" : "PassedRemainingOwnedScenarios") : "Incomplete",
                expectedCaseCount = expected, attempted, completed, notRun = expected - attempted, cancelled, failures, cases = results,
                limitations = "Only original fixtures, the two complete owned HKCU subtrees and their ancestors with observed Shared views, owned boxes and declared interruption phases. Unrelated Unknown registry views and diagnostics remain unchanged in private checkpoints; whole-hive registry-view coverage, host installation and universal recovery are not qualified." };
            try { writeSummary(summary); }
            catch (Exception secondary) when (primary != null)
            {
                try { primary.Data["OwnedQualification.SummaryError"] = secondary.ToString(); } catch { }
            }
        }
    }

    internal static async Task<SandboxCaptureCheckpoint> MissingKeyBaseline(Func<Task<SandboxRunOutcome>> query,
        Func<Task<SandboxCaptureCheckpoint>> snapshot, OwnedRegistryScope scope)
    {
        ArgumentNullException.ThrowIfNull(scope);
        var absent = await query().ConfigureAwait(false);
        if (absent.ExitCode != 1 || absent.TimedOut || !absent.LifetimeComplete || absent.ForcedTermination)
            throw new IOException("Missing-key refusal requires an actually absent boxed key and normally completed query.");
        var baseline = await snapshot().ConfigureAwait(false); RequireOwnedCheckpoint(baseline, scope); return baseline;
    }

    internal sealed class OwnedRegistryScope
    {
        private readonly string app;
        private readonly string parents;
        internal OwnedRegistryScope(string appName)
        {
            if (!System.Text.RegularExpressions.Regex.IsMatch(appName, "^AWAutonomy[a-f0-9]{32}$", System.Text.RegularExpressions.RegexOptions.CultureInvariant))
                throw new IOException("Owned registry scope requires the validated original GUID application identity.");
            app = LogicalRegistryExport.Branch("HKCU\\Software\\" + appName);
            parents = LogicalRegistryExport.Branch("HKCU\\Software\\" + appName + "Parents");
        }
        internal bool ContainsOrRequiresAncestor(string canonical) => Related(app, canonical) || Related(parents, canonical);
        private static bool Related(string branch, string canonical) => canonical == branch || canonical.StartsWith(branch + "\\", StringComparison.Ordinal)
            || branch.StartsWith(canonical + "\\", StringComparison.Ordinal);
    }
    private static string CanonicalOwnedRegistryPath(string? key)
    {
        if (string.IsNullOrEmpty(key) || key.Contains('/')) throw new IOException("Owned registry row has no supported logical scope.");
        if (key.Equals("HKCU", StringComparison.OrdinalIgnoreCase) || key.Equals("HKEY_CURRENT_USER", StringComparison.OrdinalIgnoreCase)) return "HKEY_CURRENT_USER";
        if (key.Equals("HKLM", StringComparison.OrdinalIgnoreCase) || key.Equals("HKEY_LOCAL_MACHINE", StringComparison.OrdinalIgnoreCase)) return "HKEY_LOCAL_MACHINE";
        if (key.StartsWith("HKCU\\", StringComparison.OrdinalIgnoreCase) || key.StartsWith("HKEY_CURRENT_USER\\", StringComparison.OrdinalIgnoreCase)) return LogicalRegistryExport.Branch(key);
        var prefix = key.StartsWith("HKLM\\", StringComparison.OrdinalIgnoreCase) ? 5
            : key.StartsWith("HKEY_LOCAL_MACHINE\\", StringComparison.OrdinalIgnoreCase) ? 19 : 0;
        if (prefix == 0) throw new IOException("Owned registry row has an unmapped logical scope.");
        return "HKEY_LOCAL_MACHINE" + LogicalRegistryExport.Branch("HKCU\\" + key[prefix..])["HKEY_CURRENT_USER".Length..];
    }
    private static string DiagnosticLogicalRegistryPath(string? relative)
    {
        if (string.IsNullOrEmpty(relative)) throw new IOException("Unknown registry-view diagnostic has no logical scope.");
        if (relative.StartsWith("machine\\", StringComparison.OrdinalIgnoreCase)) return CanonicalOwnedRegistryPath("HKLM\\" + relative[8..]);
        if (relative.StartsWith("user\\current\\", StringComparison.OrdinalIgnoreCase)) return CanonicalOwnedRegistryPath("HKCU\\" + relative[13..]);
        if (relative.StartsWith("user\\current_classes\\", StringComparison.OrdinalIgnoreCase)) return CanonicalOwnedRegistryPath("HKCU\\Software\\Classes\\" + relative[21..]);
        throw new IOException("Unknown registry-view diagnostic has no supported logical scope.");
    }
    private static void RequireOwnedCheckpoint(SandboxCaptureCheckpoint state, OwnedRegistryScope scope)
    {
        ArgumentNullException.ThrowIfNull(scope);
        if (!state.Quiescent || state.CoverageIssues.Any(issue => issue.Area == "Files"
            || issue.Area.StartsWith("Registry", StringComparison.Ordinal) && issue.Area != "Registry view")
            || state.PrivateDiagnostics.Any(item => item.Truncated || item.DiagnosticsTruncated))
            throw new IOException("Owned retained-state checkpoint is incomplete.");
        var unknown = new HashSet<string>(StringComparer.Ordinal);
        foreach (var row in state.Registry)
        {
            var key = CanonicalOwnedRegistryPath(row.LogicalKeyPath);
            if (row.View is not ("Shared" or "Registry32" or "Registry64" or "Unknown")
                || scope.ContainsOrRequiresAncestor(key) && row.View != "Shared")
                throw new IOException("Required owned registry scope has no observed Shared view.");
            if (row.View == "Unknown") unknown.Add(key);
        }
        if (state.CoverageIssues.Any(issue => issue.Area == "Registry view") != (unknown.Count != 0))
            throw new IOException("Registry-view metadata is not accounted for by captured rows.");
        var viewDiagnostics = state.PrivateDiagnostics.Where(item => item.Code == "RegistryViewUnknown").ToArray();
        if (unknown.Count != 0 && viewDiagnostics.Length == 0) throw new IOException("Unknown registry views lack their private diagnostic evidence.");
        foreach (var diagnostic in viewDiagnostics)
        {
            var key = DiagnosticLogicalRegistryPath(diagnostic.RelativeOwnedKeyContext);
            if (diagnostic.Area != "Registry" || !string.Equals(diagnostic.OwnedNativeRoot, state.Roots.KeyRoot, StringComparison.OrdinalIgnoreCase)
                || scope.ContainsOrRequiresAncestor(key) || !unknown.Contains(key))
                throw new IOException("Registry-view diagnostic is unaccounted for or intersects the required owned scope.");
        }
    }
    internal static void PersistOwnedCheckpoint(SandboxCaptureCheckpoint state, OwnedRegistryScope scope, Action<SandboxCaptureCheckpoint> persist)
    {
        ArgumentNullException.ThrowIfNull(scope);
        Exception? writeFailure = null;
        try { persist(state); }
        catch (Exception error) { writeFailure = error; }
        try { RequireOwnedCheckpoint(state, scope); }
        catch (Exception error) when (writeFailure != null)
        {
            var detail = writeFailure.ToString();
            error.Data["OwnedQualification.CheckpointWriteError"] = detail[..Math.Min(detail.Length, 4096)];
            throw;
        }
        if (writeFailure != null) ExceptionDispatchInfo.Capture(writeFailure).Throw();
    }
    internal static void FinalizeOwnedCleanup(CleanupOutcome cleanup, Exception? primary, Action persistAndValidate)
    {
        if (primary != null) primary.Data["OwnedQualification.Cleanup"] = cleanup;
        try { persistAndValidate(); }
        catch (Exception error)
        {
            if (primary == null) error.Data["OwnedQualification.Cleanup"] = cleanup;
            throw;
        }
    }
    private static string OwnedDiagnosticError(Exception error)
    { var text = error.ToString(); return text[..Math.Min(text.Length, 4096)]; }
    internal static void PersistOwnedRunOutcome(SandboxRunOutcome outcome, Action<SandboxRunOutcome> persist, Action<SandboxRunOutcome> require)
    {
        Exception? writeFailure = null;
        try { persist(outcome); } catch (Exception error) { writeFailure = error; }
        try { require(outcome); }
        catch (Exception error) when (writeFailure != null)
        { error.Data["OwnedQualification.OutcomeWriteError"] = OwnedDiagnosticError(writeFailure); throw; }
        if (writeFailure != null) ExceptionDispatchInfo.Capture(writeFailure).Throw();
    }
    internal sealed class OwnedCaseOutcomeRecorder(string owner, string id, string variant, string fault, SandboxCaptureLease lease,
        List<object> events, Action<string, object> write)
    {
        private int ordinal;
        internal SandboxRunOutcome? LastApplicationOutcome { get; private set; }
        internal void Record(string operation, string executable, IReadOnlyList<string> arguments, SandboxCaptureRunPurpose purpose,
            SandboxRunOutcome outcome, Action<SandboxRunOutcome> require)
            => RecordCore(operation, executable, arguments, purpose, outcome, require, false);
        internal void RecordBeforeExistingGuard(string operation, string executable, IReadOnlyList<string> arguments, SandboxCaptureRunPurpose purpose,
            SandboxRunOutcome outcome, Action<SandboxRunOutcome> requireIfWriteFails)
            => RecordCore(operation, executable, arguments, purpose, outcome, requireIfWriteFails, true);
        private void RecordCore(string operation, string executable, IReadOnlyList<string> arguments, SandboxCaptureRunPurpose purpose,
            SandboxRunOutcome outcome, Action<SandboxRunOutcome> require, bool existingLaterGuard)
        {
            if (++ordinal > 128 || operation.Length > 80 || operation.Any(character => !char.IsAsciiLetterOrDigit(character) && character != '-'))
                throw new IOException("Owned outcome receipt exceeds its closed naming or count budget.");
            var envelope = new { schemaVersion = 1, owner, caseId = id, variant, fault,
                ownedLease = new { lease.LeaseId, lease.BoxName, lease.Roots }, operation, executable, arguments = arguments.ToArray(), purpose, outcome };
            events.Add(envelope);
            if (!operation.StartsWith("tool-", StringComparison.Ordinal)) LastApplicationOutcome = outcome;
            bool written = false;
            PersistOwnedRunOutcome(outcome, _ => { write("outcome-" + ordinal.ToString("D4", CultureInfo.InvariantCulture) + ".private.json", envelope); written = true; },
                observed => { if (!existingLaterGuard || !written) require(observed); });
        }
    }
    internal static async Task RetainOwnedFailureDiagnosticAsync(Exception primary, Func<Task> retain)
    {
        try { await retain().ConfigureAwait(false); }
        catch (Exception error) { primary.Data["OwnedQualification.RefusalTraceError"] = OwnedDiagnosticError(error); }
    }
    private static string OwnedDiagnosticJson(object document)
    {
        var text = JsonSerializer.Serialize(document, OwnedJson);
        if (Encoding.UTF8.GetByteCount(text) > 16 * 1024 * 1024) throw new IOException("Owned private diagnostic exceeds its byte budget.");
        return text;
    }
    private static void WriteOwnedDiagnostic(string path, object document) => WriteNew(path, OwnedDiagnosticJson(document));
    internal static void PersistOwnedCaseEvents(Exception? primary, IReadOnlyList<object> events, Action<object> persist)
    {
        object[]? captured = null;
        try
        {
            if (events.Count > 256) throw new IOException("Owned case events exceed their closed count budget.");
            var candidate = events.ToArray();
            _ = OwnedDiagnosticJson(candidate);
            captured = candidate;
            if (primary != null) primary.Data["OwnedQualification.Events"] = captured;
            persist(new { schemaVersion = 1, events = captured, primaryType = primary?.GetType().FullName,
                primaryError = primary == null ? null : OwnedDiagnosticError(primary),
                outcomeWriteError = primary?.Data["OwnedQualification.OutcomeWriteError"], cleanup = primary?.Data["OwnedQualification.Cleanup"], cleanupError = primary?.Data["OwnedQualification.CleanupError"] });
        }
        catch (Exception error)
        {
            if (primary != null)
            {
                if (captured == null) primary.Data.Remove("OwnedQualification.Events");
                primary.Data["OwnedQualification.EventsWriteError"] = OwnedDiagnosticError(error);
            }
            else { if (captured != null) error.Data["OwnedQualification.Events"] = captured; throw; }
        }
    }
    private static void RequireCompleteCases(PreparedOwned prepared)
    {
        var expected = Variants.SelectMany(variant => DurablePhases.Select(phase => variant + "\0" + phase))
            .Concat(Refusals.Select(fault => "StringPresent\0" + fault)).Concat(new[] { "Parents\0ParentsAbsent", "Parents\0ParentsPresent" }).ToHashSet(StringComparer.Ordinal);
        if (prepared.Cases.Select(c => c.Id).Distinct(StringComparer.Ordinal).Count() != 31
            || !expected.SetEquals(prepared.Cases.Select(c => c.Variant + "\0" + c.Fault))) throw new UserInputException("Owned scenarios cannot be skipped or replaced.");
        foreach (var c in prepared.Cases)
        {
            if (c.Owner != prepared.Configuration.Owner || c.Id.Length != 3 || c.Id[0] != 'c' || !c.Id[1..].All(char.IsAsciiDigit)
                || c.PackageRelativePath != c.Id + "/package" || c.NormalRelativePath != c.Id + "/normal-launcher.bin"
                || c.LauncherFile.IndexOfAny(['/', '\\', ':']) >= 0 || !c.LauncherFile.EndsWith(".exe", StringComparison.Ordinal)) throw new UserInputException("Owned case paths or identity changed.");
            RequireHash(c.NormalSha256); RequireHash(c.FaultSha256); RequireHash(c.GeneratedSourceSha256); RequireHash(c.InstrumentedSourceSha256);
        }
    }
    private static void AssertHostNamespaceAbsent(OwnedConfiguration cfg)
    {
        using var hostKey = Microsoft.Win32.Registry.CurrentUser.OpenSubKey("Software\\" + cfg.AppName, writable: false);
        using var hostParent = Microsoft.Win32.Registry.CurrentUser.OpenSubKey("Software\\" + cfg.AppName + "Parents", writable: false);
        var roaming = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
        var local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        var hostFiles = new[] { Path.Combine(roaming, cfg.AppName), Path.Combine(roaming, cfg.AppName + "Parents"),
            Path.Combine(local, cfg.AppName), Path.Combine(Path.GetTempPath(), cfg.AppName + ".receipt.txt"), Path.Combine(Path.GetTempPath(), cfg.AppName + ".child.receipt.txt") };
        bool Present(string path)
        {
            try { _ = File.GetAttributes(path); return true; }
            catch (FileNotFoundException) { return false; }
            catch (DirectoryNotFoundException) { return false; }
        }
        if (hostKey != null || hostParent != null || hostFiles.Any(Present))
            throw new IOException("Unique original fixture host namespace is occupied; no host state was removed or overwritten.");
    }
    private static async Task<object> RunCase(OwnedConfiguration cfg, OwnedCase scenario, CancellationToken token)
    {
        var root = Within(cfg.PreparedRoot, scenario.Id); var package = Within(cfg.PreparedRoot, scenario.PackageRelativePath);
        var image = Within(package, scenario.LauncherFile); var normal = Within(cfg.PreparedRoot, scenario.NormalRelativePath);
        var faultBytes = ReadBounded(image, 16 * 1024 * 1024);
        if (Hash(faultBytes) != scenario.FaultSha256) throw new IOException("Private phase artifact changed.");
        var traceLogicalPath = Path.Combine(package, RefusalTraceFileName(cfg.Owner));
        RequirePrivateRefusalTraceAbsent(package, cfg.Owner);
        var evidence = Path.Combine(root, "evidence"); Directory.CreateDirectory(evidence);
        AssertHostNamespaceAbsent(cfg);
        var provider = new SandboxieProvider();
        var readiness = provider.InspectCapture();
        if (!readiness.Available) throw new UserInputException("Owned recovery qualification requires the exact supported installed isolated provider: " + readiness.Summary);
        // Only the two parent cases use stock RegistryKeys/delete-recreate behavior.
        // The remaining29 exact-value cases and all product legacy defaults are unchanged.
        var spec = scenario.Variant == "Parents"
            ? SandboxieBoxSpec.PackagedValidation(Path.Combine(root, "box"), ["HKCU\\Software\\" + cfg.AppName + "Parents"])
            : SandboxieBoxSpec.LeakTest(Path.Combine(root, "box"));
        var limits = new PortabilizationLimits(InstallerTimeoutSeconds: 30, ExerciseTimeoutSeconds: 80, TotalTimeoutSeconds: 180,
            MaxCaptureBytes: 256 * 1024 * 1024, MaxFiles: 10000, MaxRegistryKeys: 5000, MaxRegistryValues: 10000);
        using var caseDeadline = CancellationTokenSource.CreateLinkedTokenSource(token);
        var caseToken = caseDeadline.Token;
        var expectedNative = cfg.NativeTools.Select(pin => Path.GetFullPath(pin.Path) + "\0" + pin.Sha256.ToUpperInvariant()).ToHashSet(StringComparer.OrdinalIgnoreCase);
        if (!expectedNative.SetEquals(readiness.Tools.Select(tool => Path.GetFullPath(tool.Path) + "\0" + tool.Sha256.ToUpperInvariant())))
            throw new IOException("Native capture readiness differs from the reviewed complete tool closure.");
        var lease = await provider.OpenCaptureAsync(spec, limits, caseToken).ConfigureAwait(false);
        // Declared overrides belong to the issued file root; initialization is inside the cleanup boundary.
        var temporary = Path.Combine(spec.FileRootPath, "owned-temporary");
        var environment = new Dictionary<string, string> { ["TEMP"] = temporary, ["TMP"] = temporary };
        Task<SandboxRunOutcome>? activeRun = null;
        var events = new List<object>(); Exception? primary = null;
        var recorder = new OwnedCaseOutcomeRecorder(cfg.Owner, scenario.Id, scenario.Variant, scenario.Fault, lease, events,
            (name, document) => WriteOwnedDiagnostic(Path.Combine(evidence, name), document));
        bool instrumentedOutcomeRecorded = false;
        var key = "HKCU\\Software\\" + cfg.AppName + "\\Shared";
        var registryScope = new OwnedRegistryScope(cfg.AppName);
        string hostOriginal = scenario.Variant.StartsWith("Dword", StringComparison.Ordinal) || scenario.Variant == "StringOverDword" ? "7" : "host-original-" + cfg.Owner;
        string hostKind = scenario.Variant.StartsWith("Dword", StringComparison.Ordinal) || scenario.Variant == "StringOverDword" ? "REG_DWORD" : "REG_SZ";
        bool present = !scenario.Variant.EndsWith("Absent", StringComparison.Ordinal);
        static void RequireToolLifetime(SandboxRunOutcome outcome)
        { if (outcome.TimedOut || !outcome.LifetimeComplete || outcome.ForcedTermination) throw new IOException("Owned boxed setup/query did not complete normally."); }
        async Task<SandboxRunOutcome> ToolCore(string name, string[] args, Action<SandboxRunOutcome> require)
        {
            if (!cfg.SystemTools.TryGetValue(name, out var pinnedTool)) throw new IOException("Unreviewed fixture system tool refused.");
            VerifyPin(pinnedTool); var executable = pinnedTool.Path;
            var outcome = await provider.RunCapturedAsync(lease, executable, args, environment, TimeSpan.FromSeconds(15), caseToken, SandboxCaptureRunPurpose.Extraction).ConfigureAwait(false);
            recorder.Record(name == "reg.exe" ? "tool-reg" : "tool-cmd", executable, args, SandboxCaptureRunPurpose.Extraction, outcome, require);
            return outcome;
        }
        Task<SandboxRunOutcome> Tool(string name, params string[] args) => ToolCore(name, args, RequireToolLifetime);
        async Task Reg(params string[] args)
        { await ToolCore("reg.exe", args, result => { RequireToolLifetime(result); if (result.ExitCode != 0) throw new IOException("Owned boxed registry fixture setup failed."); }).ConfigureAwait(false); }
        async Task<SandboxCaptureCheckpoint> Snapshot(string name)
        {
            var state = await provider.CaptureAsync(lease, PortabilizationStage.Validating, caseToken).ConfigureAwait(false);
            PersistOwnedCheckpoint(state, registryScope, captured => WriteNew(Path.Combine(evidence, name + ".private.json"), JsonSerializer.Serialize(captured, OwnedJson)));
            return state;
        }
        async Task NormalRun(string name)
        {
            var result = await provider.RunCapturedAsync(lease, image, [], environment, TimeSpan.FromSeconds(20), caseToken, SandboxCaptureRunPurpose.Exercise).ConfigureAwait(false);
            events.Add(new { name, result.ExitCode, result.LifetimeComplete, result.ForcedTermination, result.TimedOut });
            recorder.Record("normal-" + name, image, [], SandboxCaptureRunPurpose.Exercise, result, observed =>
            { if (observed.ExitCode != 0 || observed.TimedOut || !observed.LifetimeComplete || observed.ForcedTermination) throw new IOException("Owned normal PAL recovery did not complete normally."); });
        }
        async Task RetainRefusalTrace()
        {
            using var diagnosticDeadline = CancellationTokenSource.CreateLinkedTokenSource(caseToken);
            diagnosticDeadline.CancelAfter(TimeSpan.FromSeconds(30));
            var state = await provider.CaptureAsync(lease, PortabilizationStage.Validating, diagnosticDeadline.Token).ConfigureAwait(false);
            if (state.LeaseId != lease.LeaseId || state.BoxName != lease.BoxName || state.Roots != lease.Roots)
                throw new IOException("Failed-run diagnostic capture does not match the issuing owned lease.");
            WriteOwnedDiagnostic(Path.Combine(evidence, "failed-run-capture.private.json"), new
            { schemaVersion = 1, classification = "DiagnosticOnly_NotQualified", sourceSha256 = scenario.GeneratedSourceSha256, state });
            if (!state.Quiescent) throw new IOException("Failed-run diagnostic capture is not quiescent; no trace reason was qualified.");
            var file = Captured(state, traceLogicalPath) ?? throw new IOException("No exact owner-bound refusal trace was observed.");
            if (!InputRules.IsWithin(file.PhysicalPath, spec.FileRootPath) || file.Bytes is < 2 or > 4096)
                throw new IOException("Refusal trace is outside its owned root or byte budget.");
            var destination = Path.Combine(evidence, "refusal-trace.private.ini");
            var fields = CopyAndDecodeOwnedRefusalTrace(file, destination, cfg.Owner, scenario.RuleId);
            var scanContext = DecodeOwnedScanContext(fields);
            WriteOwnedDiagnostic(Path.Combine(evidence, "refusal-trace-binding.private.json"), new
            { schemaVersion = 1, classification = "DiagnosticOnly_NotQualified", cfg.Owner, caseId = scenario.Id,
                lease.LeaseId, lease.BoxName, lease.Roots, sourceSha256 = scenario.GeneratedSourceSha256,
                instrumentedSourceSha256 = scenario.InstrumentedSourceSha256, normalImageSha256 = scenario.NormalSha256,
                state.CheckpointId, state.CapturedAt, file.LogicalPath, file.Sha256, file.Bytes, fields, scanContext });
        }
        try
        {
            InputRules.SafePath(temporary);
            if (!InputRules.IsWithin(temporary, spec.FileRootPath)) throw new IOException("Fixture temporary path escaped the issued box root.");
            Directory.CreateDirectory(temporary);
            if (scenario.Variant == "Parents")
                return await RunParents(cfg, scenario, provider, lease, image, temporary, environment, Tool, Reg, Snapshot, NormalRun, events, recorder, caseToken).ConfigureAwait(false);
            if (scenario.Fault != "MissingKey")
            {
                await Reg("ADD", key, "/v", "Neighbor", "/t", "REG_SZ", "/d", "neighbor-" + cfg.Owner, "/f", "/reg:64").ConfigureAwait(false);
                if (scenario.Fault == "UnsupportedOriginalType") await Reg("ADD", key, "/v", "SharedSetting", "/t", "REG_BINARY", "/d", "01020304", "/f", "/reg:64").ConfigureAwait(false);
                else if (present) await Reg("ADD", key, "/v", "SharedSetting", "/t", hostKind, "/d", hostOriginal, "/f", "/reg:64").ConfigureAwait(false);
            }
            var baseline = scenario.Fault == "MissingKey"
                ? await MissingKeyBaseline(() => Tool("reg.exe", "QUERY", key, "/reg:64"), () => Snapshot("before"), registryScope).ConfigureAwait(false)
                : await Snapshot("before").ConfigureAwait(false);
            if (scenario.Fault == "UnsupportedOriginalType")
            {
                ReplacePrivateImage(image, normal, scenario.NormalSha256);
                var refused = await provider.RunCapturedAsync(lease, image, [], environment, TimeSpan.FromSeconds(15), caseToken, SandboxCaptureRunPurpose.Exercise).ConfigureAwait(false);
                recorder.RecordBeforeExistingGuard("unsupported-refusal", image, [], SandboxCaptureRunPurpose.Exercise, refused, observed =>
                { if (observed.ExitCode == 0 || observed.TimedOut || observed.ForcedTermination || !observed.LifetimeComplete) throw new IOException("Unsupported original registry type was not refused before mutation."); });
                var after = await Snapshot("unsupported-original-type-refusal").ConfigureAwait(false);
                if (refused.ExitCode == 0 || refused.TimedOut || refused.ForcedTermination || !refused.LifetimeComplete
                    || JsonSerializer.Serialize(KeyValues(after, key), OwnedJson) != JsonSerializer.Serialize(KeyValues(baseline, key), OwnedJson)
                    || after.Files.Any(file => file.LogicalPath != null && file.LogicalPath.EndsWith(scenario.JournalRelativePath.Replace('/', '\\'), StringComparison.OrdinalIgnoreCase)))
                    throw new IOException("Unsupported original registry type was not refused before mutation.");
                return new { scenario.Id, scenario.Fault, status = "UnsupportedOriginalTypeRefusedUnchanged", refused.ExitCode };
            }
            if (scenario.Fault == "MissingKey")
            {
                ReplacePrivateImage(image, normal, scenario.NormalSha256);
                var refused = await provider.RunCapturedAsync(lease, image, [], environment, TimeSpan.FromSeconds(15), caseToken, SandboxCaptureRunPurpose.Exercise).ConfigureAwait(false);
                recorder.RecordBeforeExistingGuard("missing-refusal", image, [], SandboxCaptureRunPurpose.Exercise, refused, observed =>
                { if (observed.ExitCode == 0 || observed.TimedOut || observed.ForcedTermination || !observed.LifetimeComplete) throw new IOException("Missing target key did not refuse before mutation."); });
                var after = await Snapshot("missing-key-refusal").ConfigureAwait(false);
                var absentAfter = await Tool("reg.exe", "QUERY", key, "/reg:64").ConfigureAwait(false);
                if (refused.ExitCode == 0 || refused.TimedOut || refused.ForcedTermination || !refused.LifetimeComplete || absentAfter.ExitCode != 1 || KeyValues(after, key).Length != 0) throw new IOException("Missing target key did not refuse before mutation.");
                return new { scenario.Id, scenario.Fault, status = "DeclaredRefusalObserved", refused.ExitCode };
            }
            ReplacePrivateImage(image, normal, scenario.NormalSha256);
            await NormalRun("warmup").ConfigureAwait(false);
            var warm = await Snapshot("warmup").ConfigureAwait(false);
            AssertTarget(warm, key, present, hostKind, hostOriginal, cfg.Owner);
            var currentBefore = Captured(warm, Path.Combine(package, scenario.CurrentRelativePath));
            if (currentBefore == null) throw new IOException("Normal first run did not commit portable value data.");
            AssertPortableFrame(currentBefore, scenario, "first");
            // A new original app value is intentional and pinned by the test protocol, not arbitrary mutation.
            var modePath = Path.Combine(package, Path.GetDirectoryName(cfg.MainExecutable)!, "owned-value-mode.ini");
            File.WriteAllText(modePath, "[OwnedValue]\nRun=" + cfg.FixtureRunId + "\nKind=" + (scenario.Variant.StartsWith("Dword", StringComparison.Ordinal) ? "REG_DWORD" : "REG_SZ") + "\nValue=" + (scenario.Variant.StartsWith("Dword", StringComparison.Ordinal) ? "42" : "portable-two") + "\nParents=false\n", new UTF8Encoding(false));
            ReplacePrivateImage(image, faultBytes, scenario.FaultSha256);
            var run = activeRun = provider.RunCapturedAsync(lease, image, [], environment, TimeSpan.FromSeconds(80), caseToken, SandboxCaptureRunPurpose.Exercise);
            var marker = await WaitForPause(spec.FileRootPath, scenario, run, caseToken).ConfigureAwait(false);
            using var observer = new OwnedProcessProbe(cfg.NativeInstallationDirectory, lease, cfg.Owner);
            var identity = observer.Observe(marker.Pid, image, scenario.FaultSha256);
            bool reuseRefused = false;
            try { observer.TerminateExact(lease, cfg.Owner, identity.Pid, identity.Created + 1, image, scenario.FaultSha256); }
            catch (IOException) { reuseRefused = observer.TerminationCalls == 0; }
            if (!reuseRefused) throw new IOException("Wrong creation identity was not refused before process action.");
            observer.TerminateExact(lease, cfg.Owner, identity.Pid, identity.Created, image, scenario.FaultSha256);
            var interrupted = await run.WaitAsync(TimeSpan.FromSeconds(15), caseToken).ConfigureAwait(false);
            instrumentedOutcomeRecorded = true;
            recorder.Record("instrumented", image, [], SandboxCaptureRunPurpose.Exercise, interrupted, observed =>
            { if (observer.TerminationCalls != 1 || observed.TimedOut || !observed.LifetimeComplete || observed.ExitCode == 0) throw new IOException("Declared exact PAL interruption was not observed."); });
            var paused = await Snapshot("interrupted").ConfigureAwait(false);
            var journalFile = Captured(paused, Path.Combine(package, scenario.JournalRelativePath)) ?? throw new IOException("Durable interrupted journal is missing.");
            var originalJournal = ReadCaptured(journalFile, 32768);
            var frame = ParseFrame(originalJournal); var phase = DurablePhases.Contains(scenario.Fault) ? scenario.Fault : "Prepared";
            if (frame["Phase"] != phase || frame["Rule"] != scenario.RuleId || !frame["Digest"].Equals(FrameDigest(frame, false), StringComparison.OrdinalIgnoreCase))
                throw new IOException("Interrupted durable phase, rule or digest differs from the requested boundary.");
            // Observe the actual boxed value at the pause; a fixture that blindly writes later cannot establish application.
            bool dwordRule = scenario.Variant.StartsWith("Dword", StringComparison.Ordinal);
            bool originalPhase = phase is "Prepared" or "Restored";
            string portableKind = dwordRule ? "REG_DWORD" : "REG_SZ";
            string portableValue = phase == "Applied" ? (dwordRule ? "23" : "portable-one") : (dwordRule ? "42" : "portable-two");
            AssertTarget(paused, key, originalPhase ? present : true, originalPhase ? hostKind : portableKind,
                originalPhase ? hostOriginal : portableValue, cfg.Owner);
            var phaseCurrent = Captured(paused, Path.Combine(package, scenario.CurrentRelativePath))
                ?? throw new IOException("The paused durable phase lost its portable current frame.");
            AssertPortableFrame(phaseCurrent, scenario, phase is "Prepared" or "Applied" ? "first" : "second");
            events.Add(new { observedDurablePhase = phase, originalTargetRestored = originalPhase,
                actualTargetKind = originalPhase ? hostKind : portableKind, portableGeneration = phase is "Prepared" or "Applied" ? "first" : "second", neighborUnchanged = true });
            WriteNew(Path.Combine(evidence, "interrupted-journal.private.json"), JsonSerializer.Serialize(new { journalFile.Sha256, journalFile.Bytes, contentBase64 = Convert.ToBase64String(originalJournal) }, OwnedJson));
            events.Add(new { marker.Phase, identity.Pid, identity.Created, exactImageSha256 = scenario.FaultSha256, allRoots = lease.Roots, wrongCreationRefused = reuseRefused });
            ReplacePrivateImage(image, normal, scenario.NormalSha256);
            if (Refusals.Contains(scenario.Fault))
            {
                await RunRefusal(scenario, cfg, provider, lease, key, frame, journalFile, originalJournal, paused, image, environment, Reg, Snapshot, events, recorder, caseToken).ConfigureAwait(false);
                return new { scenario.Id, scenario.Fault, status = "DeclaredRefusalAndRetainedRecoveryObserved", events };
            }
            await NormalRun("recover").ConfigureAwait(false);
            var recovered = await Snapshot("recovered").ConfigureAwait(false);
            AssertTarget(recovered, key, present, hostKind, hostOriginal, cfg.Owner);
            var current = Captured(recovered, Path.Combine(package, scenario.CurrentRelativePath)) ?? throw new IOException("Recovered portable current data missing.");
            AssertPortableFrame(current, scenario, "second");
            RetainKnownFrames(recovered, package, scenario, evidence);
            return new { scenario.Id, scenario.Variant, scenario.Fault, status = "ExactPhaseRecoveryObserved", events };
        }
        catch (Exception error)
        {
            primary = error;
            if (activeRun != null && !instrumentedOutcomeRecorded)
            {
                if (!activeRun.IsCompleted) caseDeadline.Cancel();
                try
                {
                    var observed = await activeRun.WaitAsync(TimeSpan.FromSeconds(30)).ConfigureAwait(false);
                    instrumentedOutcomeRecorded = true;
                    try { recorder.Record("instrumented-after-failure", image, [], SandboxCaptureRunPurpose.Exercise, observed, _ => { }); }
                    catch (Exception diagnosticError) { error.Data["OwnedQualification.OutcomeWriteError"] = OwnedDiagnosticError(diagnosticError); }
                }
                catch (Exception stopped) { error.Data["OwnedQualification.ActiveRunStop"] = stopped.ToString(); }
            }
            if (recorder.LastApplicationOutcome?.ExitCode == 4)
                await RetainOwnedFailureDiagnosticAsync(error, RetainRefusalTrace).ConfigureAwait(false);
            throw;
        }
        finally
        {
            using var cleanupDeadline = new CancellationTokenSource(TimeSpan.FromSeconds(30));
            Exception? finalizationError = null; CleanupOutcome? observedCleanup = null;
            try
            {
                var cleanup = await provider.CloseCaptureAsync(lease, cleanupDeadline.Token).ConfigureAwait(false);
                observedCleanup = cleanup;
                FinalizeOwnedCleanup(cleanup, primary, () =>
                {
                    WriteNew(Path.Combine(evidence, "cleanup.json"), JsonSerializer.Serialize(cleanup, OwnedJson));
                    AssertHostNamespaceAbsent(cfg);
                    if (cleanup.Status != "Removed" && primary == null)
                        throw new IOException("Owned box cleanup is incomplete; reported roots and evidence retained.");
                });
            }
            catch (Exception cleanupError)
            {
                if (primary == null)
                {
                    finalizationError = cleanupError;
                    throw;
                }
                primary.Data["OwnedQualification.CleanupError"] = cleanupError.ToString();
            }
            finally
            {
                try { PersistOwnedCaseEvents(primary ?? finalizationError, events, document => WriteOwnedDiagnostic(Path.Combine(evidence, "case-events.private.json"),
                    new { schemaVersion = 1, cfg.Owner, caseId = scenario.Id, ownedLease = lease, cleanup = observedCleanup, document })); }
                catch (Exception eventError) { if (observedCleanup != null) eventError.Data["OwnedQualification.Cleanup"] = observedCleanup; throw; }
            }
        }
    }
}

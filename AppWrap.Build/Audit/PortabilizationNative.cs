using System.Collections.Immutable;
using System.Diagnostics;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.TestHarness;

namespace AppWrap.Build.Audit;

public sealed partial class PortabilizationService
{
    private sealed record NativeSelection(NativePortabilityCandidate Candidate, string DataSource);
    internal enum NativeRefusalGuard { ExpectedConfigMissing, OutsideFileChanges, OutsideRegistryChanges, CounterContinuity, RelocationContinuity }
    private static string ExpandNative(string value, string data) => value.Replace("%PAL:DataDir%", data, StringComparison.Ordinal);

    private static async Task<NativeSelection?> TryNativeCandidate(ISandboxCaptureProvider capture, NativePortabilityCandidate? candidate,
        string recovered, string selected, ImmutableArray<string> exerciseArguments, string work, string evidence,
        PortabilizationLimits limits, ImmutableArray<PortabilizationCoverage>.Builder coverage,
        ImmutableArray<PortabilizationDecision>.Builder decisions, ImmutableArray<NativePortabilityEvidence>.Builder nativeEvidence,
        List<CleanupOutcome> cleanup, PrivateRunContext runReceipts, CancellationToken token, ImmutableArray<PortabilizationValueRule> valueRules,
        IReadOnlyList<PortabilizationToolIdentity> plannedTools)
    {
        if (candidate == null) return null;
        var pe = FileVersionInfo.GetVersionInfo(Path.Combine(recovered, selected));
        string version;
        try { version = InputRules.PackageVersion(pe.ProductVersion ?? pe.FileVersion ?? ""); }
        catch (UserInputException) { version = ""; }
        if (PortabilizationPolicy.Identity(pe.ProductName ?? "") != PortabilizationPolicy.Identity(candidate.ProductName)
            || version != InputRules.PackageVersion(candidate.ProductVersion))
        {
            nativeEvidence.Add(new(candidate.Id, PortabilizationCoverageState.Unavailable, "The selected application's PE product/version does not match this documented candidate; declarative PAL handling remains selected."));
            return null;
        }
        if (capture is not ISandboxNativeLaunchProvider native)
        {
            nativeEvidence.Add(new(candidate.Id, PortabilizationCoverageState.Unavailable, "Application-only boxed environment launch is unavailable; no outer host environment override was attempted."));
            return null;
        }
        SandboxCaptureLease? lease = null;
        var boxRoot = Path.Combine(work, "native-box");
        NativeSelection? selection = null;
        Exception? primaryFailure = null;
        try
        {
            lease = await capture.OpenCaptureAsync(SandboxieBoxSpec.LeakTest(boxRoot), limits, token).ConfigureAwait(false);
            var temporary = OwnedTemporaryEnvironment(OwnedFileRoot(lease));
            var baseline = await InitializeNativeBaseline(capture, lease, temporary, evidence, runReceipts, plannedTools, token).ConfigureAwait(false);
            var package = Path.Combine(work, "native-probe"); var payload = Path.Combine(package, "App");
            CopyTree(recovered, payload, limits, token);
            var data = Path.Combine(package, "Data"); Directory.CreateDirectory(data);
            string? lastNativeRun = null;
            void Refuse(NativeRefusalGuard guard, string name, SandboxCaptureCheckpoint previous, SandboxCaptureCheckpoint current, string dataPath)
            {
                WriteNativeRefusal(evidence, candidate, guard, lease, baseline, previous, current, name, dataPath, temporary["TEMP"], lastNativeRun);
            }
            async Task<SandboxCaptureCheckpoint> Run(string app, string dataPath, string name, SandboxCaptureCheckpoint previous)
            {
                var environment = candidate.Environment.ToDictionary(entry => entry.Name, entry => ExpandNative(entry.Value, dataPath), StringComparer.OrdinalIgnoreCase);
                var arguments = exerciseArguments.Concat(candidate.Arguments.Select(argument => ExpandNative(argument, dataPath))).ToArray();
                var nativeReceipt = runReceipts.Next(PortabilizationStage.Exercising, PrivateRunAction.NativeExercise);
                lastNativeRun = nativeReceipt.Id;
                var result = await nativeReceipt.RunAsync(runToken => native.RunApplicationWithEnvironmentAsync(lease!, app, arguments, environment, temporary,
                    TimeSpan.FromSeconds(limits.ExerciseTimeoutSeconds), runToken), token).ConfigureAwait(false);
                nativeReceipt.Require(result, "documented native configuration A/B exercise");
                var checkpoint = await Checkpoint(capture, lease, PortabilizationStage.CapturingRuntime, evidence, name, token).ConfigureAwait(false);
                RequireCapture(checkpoint);
                foreach (var expected in candidate.ExpectedConfigPaths)
                    if (!checkpoint.Files.Any(file => file.DeletionState == "Present" && file.LogicalPath?.Equals(Path.Combine(dataPath, expected), StringComparison.OrdinalIgnoreCase) == true))
                    {
                        Refuse(NativeRefusalGuard.ExpectedConfigMissing, name, previous, checkpoint, dataPath);
                        throw new IncompleteCapture("The native option did not produce its exact documented portable configuration path.");
                    }
                if (HasNativeFileChanges(previous, checkpoint, dataPath, temporary["TEMP"]))
                {
                    Refuse(NativeRefusalGuard.OutsideFileChanges, name, previous, checkpoint, dataPath);
                    throw new IncompleteCapture("The native option left new data outside its declared portable configuration; it was not selected.");
                }
                if (HasNewRegistryState(previous, checkpoint, valueRules))
                {
                    Refuse(NativeRefusalGuard.OutsideRegistryChanges, name, previous, checkpoint, dataPath);
                    throw new IncompleteCapture("The native option left new data outside its declared portable configuration; it was not selected.");
                }
                return checkpoint;
            }
            var first = await Run(Path.Combine(payload, selected), data, "native-first", baseline).ConfigureAwait(false);
            var second = await Run(Path.Combine(payload, selected), data, "native-second", first).ConfigureAwait(false);
            if (!CounterAdvanced(ObservedPreferenceCounters(first, package), ObservedPreferenceCounters(second, package)))
            {
                Refuse(NativeRefusalGuard.CounterContinuity, "native-second", first, second, data);
                throw new IncompleteCapture("The native option did not prove actual recognized preference continuity across two launches.");
            }
            var captured = Path.Combine(evidence, "native-data.private");
            ExportPayload(lease, second, data, captured, limits, token);
            var relocated = Path.Combine(work, "native-relocated");
            CopyTree(recovered, Path.Combine(relocated, "App"), limits, token);
            CopyTree(captured, Path.Combine(relocated, "Data"), limits, token);
            var third = await Run(Path.Combine(relocated, "App", selected), Path.Combine(relocated, "Data"), "native-relocated", second).ConfigureAwait(false);
            if (!CounterAdvanced(ObservedPreferenceCounters(second, package), ObservedPreferenceCounters(third, relocated)))
            {
                Refuse(NativeRefusalGuard.RelocationContinuity, "native-relocated", second, third, Path.Combine(relocated, "Data"));
                throw new IncompleteCapture("Native preferences did not continue at the relocated configuration path.");
            }
            selection = new(candidate, captured);
            nativeEvidence.Add(new(candidate.Id, PortabilizationCoverageState.Verified,
                "Exact product/version and local documentation matched; actual application preferences advanced in portable Data through two launches and relocation, with no observed data outside the declared scope."));
            coverage.Add(new(PortabilizationStage.Exercising, "NativeConfigurationAB", PortabilizationCoverageState.Verified,
                "Baseline behavior and the documented candidate were exercised in separate owned boxes; app-specific environment was supplied only to boxed inner Start/target processes."));
        }
        catch (OperationCanceledException error) { primaryFailure = error; throw; }
        catch (Exception error) when (!runReceipts.EvidenceFailed && error is (IncompleteCapture or NeedsInput or UserInputException or IOException or InvalidOperationException))
        {
            nativeEvidence.Add(new(candidate.Id, PortabilizationCoverageState.Incomplete,
                "The bounded native candidate did not satisfy its declared behavior; declarative PAL rules remain selected. Private A/B evidence was retained."));
            decisions.Add(new("NativeCandidateFallback", "The native configuration candidate was not verified; safe declarative settings handling is retained.", false));
        }
        catch (Exception error) { primaryFailure = error; throw; }
        finally
        {
            if (lease != null)
            {
                var closed = await CloseCapture(capture, lease).ConfigureAwait(false);
                // Preserve optional A/B recovery bytes privately before successful overall scratch cleanup.
                CompleteNativeCaptureRecovery(closed, primaryFailure, lease, boxRoot, evidence, cleanup,
                    () => CopyTree(boxRoot, Path.Combine(evidence, "native-box.private"), limits, token));
            }
        }
        return selection;
    }

    internal static void WriteNativeRefusal(string evidence, NativePortabilityCandidate candidate, NativeRefusalGuard guard, SandboxCaptureLease lease,
        SandboxCaptureCheckpoint baseline, SandboxCaptureCheckpoint previous, SandboxCaptureCheckpoint current, string checkpointName,
        string dataRoot, string temporaryRoot, string? runId)
    {
        if (!Enum.IsDefined(guard) || checkpointName is not ("native-first" or "native-second" or "native-relocated")
            || candidate.Id.Length > 128 || candidate.ExpectedConfigPaths.Length > 64 || candidate.ExpectedConfigPaths.Any(path => path.Length > 2048)
            || dataRoot.Length > 2048 || temporaryRoot.Length > 2048 || runId == null || runId.Length > 128)
            throw new IncompleteCapture("Native refusal evidence exceeds its controlled contract.");
        foreach (var snapshot in new[] { baseline, previous, current })
            if (snapshot.LeaseId != lease.LeaseId || snapshot.BoxName != lease.BoxName || snapshot.Roots != lease.Roots)
                throw new IncompleteCapture("Native refusal checkpoint identity differs from its owned lease.");
        WritePrivate(Path.Combine(evidence, "native-refusal.private.json"), new { SchemaVersion = 1, Code = "NativeCandidateRefused",
            Guard = guard.ToString(), CandidateId = candidate.Id, DataRoot = dataRoot, OwnedTempRoot = temporaryRoot,
            ExpectedConfigPaths = candidate.ExpectedConfigPaths, NativeExerciseRunId = runId,
            OwnedLease = new { lease.LeaseId, lease.BoxName, lease.Roots },
            Baseline = new { Name = "native-before", baseline.CheckpointId, baseline.CapturedAt },
            Previous = new { Name = checkpointName == "native-first" ? "native-before" : checkpointName == "native-second" ? "native-first" : "native-second", previous.CheckpointId, previous.CapturedAt },
            Current = new { Name = checkpointName, current.CheckpointId, current.CapturedAt } });
    }

    internal static void CompleteNativeCaptureRecovery(CleanupOutcome closed, Exception? primaryFailure, SandboxCaptureLease lease, string boxRoot,
        string evidence, List<CleanupOutcome> cleanup, Action copy)
    {
        cleanup.Add(closed);
        if (closed.Status != "Removed")
        {
            if (primaryFailure != null) { OperationCleanup.Attach(primaryFailure, closed); return; }
            throw new IncompleteCapture("The native A/B box could not be closed safely; no further build or validation stage was started.");
        }
        if (primaryFailure != null || !Directory.Exists(boxRoot)) return;
        var destination = Path.Combine(evidence, "native-box.private");
        InputRules.SafePath(boxRoot); InputRules.SafePath(destination);
        try { copy(); }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            cleanup.Add(new("Retained", [boxRoot, destination],
                ["Optional native raw recovery copy was incomplete; owned source and partial private export remain retained."]));
            try
            {
                WritePrivate(Path.Combine(evidence, "native-recovery-copy.private.json"), new { SchemaVersion = 1,
                    Code = "NativeRawRecoveryCopyUnavailable", SourceRoot = boxRoot, PartialDestination = destination,
                    ErrorType = Limit(error.GetType().FullName, 128), CloseStatus = closed.Status,
                    OwnedLease = new { lease.LeaseId, lease.BoxName, lease.Roots } });
            }
            catch (Exception diagnosticError) when (diagnosticError is IOException or UnauthorizedAccessException) { }
        }
    }

    internal static async Task<SandboxCaptureCheckpoint> InitializeNativeBaseline(ISandboxCaptureProvider capture, SandboxCaptureLease lease,
        IReadOnlyDictionary<string, string> temporary, string evidence, PrivateRunContext runReceipts,
        IReadOnlyList<PortabilizationToolIdentity> plannedTools, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        var exporters = plannedTools.Where(tool => tool.Role == "RegistryExport/Registry64").ToArray();
        var expected = Path.Combine(Environment.SystemDirectory, "reg.exe");
        if (exporters.Length != 1 || !Path.IsPathFullyQualified(exporters[0].Path)
            || !Path.GetFullPath(exporters[0].Path).Equals(Path.GetFullPath(expected), StringComparison.OrdinalIgnoreCase))
            throw new IncompleteCapture("Native baseline initialization requires the single planned native OS registry tool.");
        var tool = exporters[0];
        using var pin = PortabilizationFiles.Open(tool.Path);
        if (!PortabilizationFiles.Hash(tool.Path, 256L * 1024 * 1024, token).Equals(tool.Sha256, StringComparison.OrdinalIgnoreCase))
            throw new IncompleteCapture("The planned native baseline initialization tool changed.");
        var receipt = runReceipts.Next(PortabilizationStage.Preparing, PrivateRunAction.NativeBaselineInitialization);
        var outcome = await receipt.RunAsync(runToken => capture.RunCapturedAsync(lease, tool.Path, ["/?"], temporary,
            TimeSpan.FromSeconds(30), runToken, SandboxCaptureRunPurpose.Extraction), token).ConfigureAwait(false);
        receipt.Require(outcome, "owned native baseline initialization");
        receipt.RequireCompleteNativeInitializationEvidence(outcome);
        var baseline = await Checkpoint(capture, lease, PortabilizationStage.Preparing, evidence, "native-before", token).ConfigureAwait(false);
        RequireCapture(baseline);
        return baseline;
    }

    private static IsolatedProfileSynthesis NativeProfile(string selected, NativePortabilityCandidate candidate, IsolatedProfileSynthesis baseline)
    {
        var launcher = Core.PortableProfiles.IniDocument.Empty;
        launcher.SetValue("Launch", "ProgramExecutable", "Payload\\" + selected.Replace('/', '\\'));
        var executableParent = Path.GetDirectoryName(selected.Replace('/', Path.DirectorySeparatorChar));
        launcher.SetValue("Launch", "WorkingDirectory", "%PAL:AppDir%\\Payload" + (string.IsNullOrEmpty(executableParent) ? "" : "\\" + executableParent));
        launcher.SetValue("Launch", "WaitForProgram", "true");
        var directoryMovePolicy = baseline.Profile.Launcher.GetValue("Launch", "DirectoryMoveOK");
        if (directoryMovePolicy != null) launcher.SetValue("Launch", "DirectoryMoveOK", directoryMovePolicy);
        if (candidate.Arguments.Length > 0) launcher.SetValue("Launch", "CommandLineArguments", string.Join(" ", candidate.Arguments.Select(NativeArgument)));
        foreach (var entry in candidate.Environment) launcher.AppendEntry("Environment", entry.Name, entry.Value);
        foreach (var entry in baseline.Profile.Launcher.Entries("RegistryValueBackupDelete")) launcher.AppendEntry("RegistryValueBackupDelete", entry.Key, entry.Value);
        if (launcher.Entries("RegistryValueBackupDelete").Any()) launcher.SetValue("Activate", "Registry", "true");
        return new(Core.PortableProfiles.PortableProfileCodec.FromIniTexts(launcher.Serialize(), "", null, null, Core.PortableProfiles.PortableExecutionKind.Pal),
            baseline.Findings, candidate.ExpectedConfigPaths);
    }
    private static string NativeArgument(string argument)
    {
        if (!argument.Contains("%PAL:DataDir%", StringComparison.Ordinal) && !argument.Any(c => char.IsWhiteSpace(c) || c == '"')) return argument;
        var result = new System.Text.StringBuilder("\""); int slashes = 0;
        foreach (var c in argument)
        {
            if (c == '\\') { slashes++; continue; }
            if (c == '"') { result.Append('\\', slashes * 2 + 1).Append(c); slashes = 0; continue; }
            result.Append('\\', slashes).Append(c); slashes = 0;
        }
        return result.Append('\\', slashes * 2).Append('"').ToString();
    }
    private static void SeedNativePreferences(NativeSelection native, string packageSource, CancellationToken token)
    {
        foreach (var relative in native.Candidate.ExpectedConfigPaths)
        {
            var source = Path.Combine(native.DataSource, relative); if (!File.Exists(source)) continue;
            var extension = Path.GetExtension(source);
            if (!PortabilizationPolicy.IsSafePreferenceSeed(extension, PortabilizationFiles.ReadText(source, 16384))) continue;
            CopyVerified(source, Path.Combine(packageSource, "App", "DefaultData", relative), PortabilizationFiles.Hash(source, 16384, token), 16384, token);
        }
    }

    private static bool HasNativeFileChanges(SandboxCaptureCheckpoint before, SandboxCaptureCheckpoint after, string data, string temporary)
    {
        static string Identity(SandboxCapturedFile file) => file.BoxRelativePath.ToUpperInvariant() + "\0" + (file.LogicalPath ?? "").ToUpperInvariant()
            + "\0" + file.Sha256.ToUpperInvariant() + "\0" + file.Bytes + "\0" + file.DeletionState;
        bool Outside(SandboxCapturedFile file) => !IsBelow(file.LogicalPath, data) && !IsBelow(file.LogicalPath, temporary);
        var previous = before.Files.Where(Outside).Select(Identity).ToHashSet(StringComparer.Ordinal);
        // Set equality rejects new tombstones, unsupported states and unexplained disappearances.
        // An unchanged previously observed tombstone is not a new effect.
        return !previous.SetEquals(after.Files.Where(Outside).Select(Identity));
    }

    private static bool HasNewRegistryState(SandboxCaptureCheckpoint before, SandboxCaptureCheckpoint after, ImmutableArray<PortabilizationValueRule> allowed)
    {
        static string Identity(SandboxCapturedRegistryValue value) => value.LogicalKeyPath.ToUpperInvariant() + "\0" + value.Name.ToUpperInvariant()
            + "\0" + value.Kind + "\0" + value.View + "\0" + value.DeletionState + "\0" + System.Text.Json.JsonSerializer.Serialize(value.Data);
        bool Outside(SandboxCapturedRegistryValue value) => !allowed.Any(rule => value.View == rule.View
            && value.LogicalKeyPath.Equals(rule.LogicalKeyPath, StringComparison.OrdinalIgnoreCase) && value.Name.Equals(rule.ValueName, StringComparison.OrdinalIgnoreCase)
            && (value.Kind switch { "String" => "REG_SZ", "DWord" => "REG_DWORD", _ => value.Kind }) == rule.Kind);
        var baseline = before.Registry.Where(Outside).Select(Identity).ToHashSet(StringComparer.Ordinal);
        return !baseline.SetEquals(after.Registry.Where(Outside).Select(Identity));
    }
}

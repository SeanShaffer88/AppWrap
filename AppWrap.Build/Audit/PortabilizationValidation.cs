using System.Collections.Immutable;
using System.Text;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.BuildPlanning;
using AppWrap.Core.Pipeline;
using AppWrap.Core.TestHarness;

namespace AppWrap.Build.Audit;

public sealed partial class PortabilizationService
{
    internal sealed record ValidationResult(PortabilizationValidationStatus Status, ImmutableArray<PortabilizationCoverage> Coverage);

    internal static async Task<ValidationResult> ValidatePackage(ISandboxCaptureProvider capture, SandboxCaptureLease lease,
        string builtPackage, IsolatedProfileSynthesis synthesis, PortabilizationMetadata metadata, string profile,
        IReadOnlyDictionary<string, string> environment, ImmutableArray<string> exerciseArguments, string work, string evidence,
        PortabilizationLimits limits, PrivateRunContext runReceipts, IReadOnlyList<PortabilizationToolIdentity> plannedTools, CancellationToken token, IsolatedProfileSynthesis? restorationProfile = null, IReadOnlyList<PortabilizationValueRule>? valueRules = null, IReadOnlyList<GeneratedValueStorage>? valueStorage = null,
        ImmutableArray<CapturedInputIdentity> compilerInputs = default)
    {
        token.ThrowIfCancellationRequested();
        // The caller supplies the canonical build-plan profile, not the retained restoration profile.
        // An authored warning/denial is never silently changed to make unattended validation pass.
        var relocationPolicy = synthesis.Profile.Launcher.GetValue("Launch", "DirectoryMoveOK");
        if (!string.Equals(relocationPolicy, "yes", StringComparison.OrdinalIgnoreCase))
        {
            var denied = string.Equals(relocationPolicy, "no", StringComparison.OrdinalIgnoreCase);
            var requiresPolicy = relocationPolicy == null || string.Equals(relocationPolicy, "warn", StringComparison.OrdinalIgnoreCase);
            throw new NeedsInput(denied ? "RelocationUnsupported" : requiresPolicy ? "RelocationPolicyRequired" : "InvalidRelocationPolicy",
                denied ? "The built launcher forbids directory relocation; unattended relocation validation was not started."
                : requiresPolicy ? "Unattended relocation validation requires an explicitly authored Launch/DirectoryMoveOK=yes policy."
                : "The built launcher has an invalid directory relocation policy; validation was not started.");
        }
        var context = PathContext(profile, builtPackage);
        var local = Path.Combine(work, "validate-package"); CopyTree(builtPackage, local, limits, token);
        var launchers = Directory.GetFiles(local, "*.exe", SearchOption.TopDirectoryOnly);
        if (launchers.Length != 1) throw new IncompleteCapture("The built package does not have one identified root launcher.");
        var launcherName = Path.GetFileName(launchers[0]);
        var nonce = Guid.NewGuid().ToString("N");
        var sentinelName = "__AppWrapRestore_" + nonce;
        var sentinelValue = "owned-" + nonce;
        var seed = Path.Combine(work, "validation-seed"); Directory.CreateDirectory(seed);
        var markerName = sentinelName + ".txt";
        var markerSource = Path.Combine(seed, markerName); WriteText(markerSource, sentinelValue);
        var markerHash = PortabilizationFiles.Hash(markerSource, 1024, token);
        var isNative = restorationProfile != null;
        var restore = restorationProfile ?? synthesis;
        var registryKeys = ValidationRegistryMetadata.WholeKeyBranches(synthesis, restorationProfile).ToArray();
        var dataTargets = restore.Profile.Launcher.Entries("DirectoriesMove").Select(e => (e.Key, Target: ResolveDataPath(e.Value, context))).ToArray();
        var exactValues = valueRules ?? [];
        var persistentStorage = valueStorage ?? [];
        var validationBranches = ValidationRegistryMetadata.AppBranches(synthesis, restorationProfile, valueRules);
        ControlMetadataContext? controls = null;
        if (ValidationRegistryMetadata.Active(synthesis, valueRules))
        {
            var probe = await ValidationRegistryMetadata.CompileAsync(ValidationRegistryMetadata.Derive(validationBranches),
                compilerInputs, lease, work, evidence, token).ConfigureAwait(false);
            controls = new(lease, probe, evidence, limits, token);
        }
        var exporters = AppWrap.Build.Pipeline.BoxedRegistryTools.Qualify(token);
        foreach (var exporter in exporters)
            if (plannedTools.Count(tool => tool.Role == "RegistryExport/" + exporter.View && tool.Path == exporter.Path && tool.Sha256 == exporter.Sha256) != 1)
                throw new IncompleteCapture("The two OS registry exporter identities differ from the immutable reviewed plan.");
        var requirements = registryKeys.Select(key => (Branch: LogicalRegistryExport.Branch(key), Name: sentinelName))
            .Concat(exactValues.Select(rule => (Branch: LogicalRegistryExport.Branch(rule.LogicalKeyPath), Name: sentinelName + "_neighbor")))
            .GroupBy(item => item.Branch, StringComparer.Ordinal).Select(group => new RegistryBranchRequirement(group.Key, group.Select(item => item.Name).Distinct(StringComparer.Ordinal).ToImmutableArray())).ToImmutableArray();
        if (requirements.Length > 16) throw new IncompleteCapture("Synthetic logical registry validation exceeds its sixteen-branch budget.");
        var registryReceipts = new RegistryReceiptContext(lease, evidence, nonce, requirements, exporters, limits, token);
        registryReceipts.PrepareDirectory(local); // Exact new owned clone parent only; no host receipt file is read or created.
        var reg = Path.Combine(Environment.SystemDirectory, "reg.exe");
        var robocopy = Path.Combine(Environment.SystemDirectory, "robocopy.exe");
        async Task<SandboxRunOutcome> RunTool(string tool, IReadOnlyList<string> arguments, bool copy = false, bool metadataProbe = false)
        {
            var toolReceipt = runReceipts.Next(PortabilizationStage.Validating, copy ? PrivateRunAction.ValidationCopy : PrivateRunAction.ValidationTool);
            var result = await toolReceipt.RunAsync(runToken => capture.RunCapturedAsync(lease, tool, arguments, environment,
                TimeSpan.FromSeconds(30), runToken, SandboxCaptureRunPurpose.Extraction), token).ConfigureAwait(false);
            if (copy && result.ExitCode is >= 0 and <= 7 && !result.TimedOut && result.LifetimeComplete && !result.ForcedTermination) return result;
            var phase = metadataProbe ? ValidationRegistryMetadata.DescribeFailure(result) : null;
            toolReceipt.Require(result, phase == null ? "synthetic boxed validation setup" : "closed registry metadata probe: " + phase); return result;
        }
        foreach (var key in registryKeys)
            foreach (var view in new[] { "32", "64" })
                await RunTool(reg, ["ADD", key, "/v", sentinelName, "/t", "REG_SZ", "/d", sentinelValue, "/f", "/reg:" + view]).ConfigureAwait(false);
        foreach (var rule in exactValues)
        {
            await RunTool(reg, ["ADD", rule.LogicalKeyPath, "/v", rule.ValueName, "/t", rule.Kind, "/d", rule.Kind == "REG_DWORD" ? "42" : sentinelValue, "/f", "/reg:64"]).ConfigureAwait(false);
            foreach (var view in new[] { "32", "64" })
                await RunTool(reg, ["ADD", rule.LogicalKeyPath, "/v", sentinelName + "_neighbor", "/t", "REG_SZ", "/d", sentinelValue, "/f", "/reg:" + view]).ConfigureAwait(false);
        }
        foreach (var target in dataTargets)
            await RunTool(robocopy, [seed, target.Target, markerName, "/COPY:DAT", "/R:0", "/W:0", "/NFL", "/NDL", "/NJH", "/NJS"], true).ConfigureAwait(false);
        var before = await Checkpoint(capture, lease, PortabilizationStage.Validating, evidence, "validation-before", token).ConfigureAwait(false);
        RequireCapture(before);
        var baselineRegistry = await registryReceipts.Collect(local, "validation-before", before, capture,
            (tool, arguments) => RunTool(tool, arguments)).ConfigureAwait(false);
        var baselineControls = controls == null ? null : await controls.Collect("validation-before", before, capture,
            (tool, arguments) => RunTool(tool, arguments, metadataProbe: true)).ConfigureAwait(false);
        if (baselineControls != null)
        {
            try { ValidationRegistryMetadata.RequireBaseline(baselineControls.Probe.Requirements, baselineControls.State); }
            catch (InvalidDataException) { throw new IncompleteCapture("The baseline metadata query is incomplete or an exact PAL backup leaf is occupied; the portable launcher was not run."); }
        }
        var logicalProofs = new Dictionary<SandboxCaptureCheckpoint, LogicalRestorationProof>(ReferenceEqualityComparer.Instance);
        var coverage = ImmutableArray.CreateBuilder<PortabilizationCoverage>();
        coverage.AddRange(Coverage(before));
        if (controls == null) coverage.Add(new(PortabilizationStage.Validating, "RegistryControlMetadata", PortabilizationCoverageState.Observed,
            "Not applicable: the actual launcher has no active whole-key or exact-value cleanup; existing legacy validation and complete synthetic app-branch checks are retained."));
        var requiredPersistent = exactValues.Where(rule => rule.Disposition == PortabilizationValueDisposition.Persistent).ToArray();
        if (persistentStorage.Count != requiredPersistent.Length || persistentStorage.Select(item => item.RuleId).Distinct(StringComparer.Ordinal).Count() != persistentStorage.Count
            || persistentStorage.Any(item => !requiredPersistent.Any(rule => rule.LogicalKeyPath.Equals(item.Rule.LogicalKeyPath, StringComparison.OrdinalIgnoreCase)
                && rule.ValueName.Equals(item.Rule.ValueName, StringComparison.OrdinalIgnoreCase) && rule.Kind == item.Rule.Kind && rule.View == item.Rule.View)))
        {
            coverage.Add(new(PortabilizationStage.Validating, "ExactValuePersistence", PortabilizationCoverageState.Incomplete, "The requested persistent value lacks an exact generated storage identity."));
            return new(PortabilizationValidationStatus.Incomplete, coverage.ToImmutable());
        }
        async Task RestoreCheck(SandboxCaptureCheckpoint after, string package, string phase)
        {
            RequireCapture(after);
            var currentRegistry = await registryReceipts.Collect(package, phase, after, capture,
                (tool, arguments) => RunTool(tool, arguments)).ConfigureAwait(false);
            var logicalProof = registryReceipts.Verify(before, after, baselineRegistry, currentRegistry, sentinelValue);
            if (controls != null && baselineControls != null)
            {
                var currentControls = await controls.Collect(phase, after, capture,
                    (tool, arguments) => RunTool(tool, arguments, metadataProbe: true)).ConfigureAwait(false);
                logicalProof = logicalProof with { Controls = VerifyControlRestoration(lease, before, after, logicalProof, baselineControls, currentControls,
                    capture as AppWrap.Build.Pipeline.SandboxieProvider) };
            }
            logicalProofs.Add(after, logicalProof);
            foreach (var target in dataTargets)
            {
                var logical = Path.Combine(target.Target, markerName);
                var restored = after.Files.SingleOrDefault(f => f.DeletionState == "Present" && f.LogicalPath?.Equals(logical, StringComparison.OrdinalIgnoreCase) == true);
                if (restored == null || !restored.Sha256.Equals(markerHash, StringComparison.OrdinalIgnoreCase))
                    throw new IncompleteCapture("The synthetic boxed preexisting data file was not restored.");
                var expected = before.Files.Where(f => f.DeletionState == "Present" && IsBelow(f.LogicalPath, target.Target))
                    .Select(f => Path.GetRelativePath(target.Target, f.LogicalPath!) + "\0" + f.Sha256).Order(StringComparer.OrdinalIgnoreCase);
                var actual = after.Files.Where(f => f.DeletionState == "Present" && IsBelow(f.LogicalPath, target.Target))
                    .Select(f => Path.GetRelativePath(target.Target, f.LogicalPath!) + "\0" + f.Sha256).Order(StringComparer.OrdinalIgnoreCase);
                if (!expected.SequenceEqual(actual, StringComparer.OrdinalIgnoreCase)) throw new IncompleteCapture("The synthetic boxed data directory was not restored exactly.");
            }
        }
        async Task<SandboxCaptureCheckpoint> Launch(string package, string name)
        {
            var launchReceipt = runReceipts.Next(PortabilizationStage.Validating, PrivateRunAction.ValidationLaunch);
            var outcome = await launchReceipt.RunAsync(runToken => capture.RunCapturedAsync(lease, Path.Combine(package, launcherName), exerciseArguments, environment,
                TimeSpan.FromSeconds(limits.ExerciseTimeoutSeconds), runToken, SandboxCaptureRunPurpose.Exercise), token).ConfigureAwait(false);
            var checkpoint = await ValidationCheckpointAfterRunAsync(capture, lease, launchReceipt, outcome, evidence, name, package, limits, token).ConfigureAwait(false);
            await RestoreCheck(checkpoint, package, name).ConfigureAwait(false);
            return checkpoint;
        }
        var first = await Launch(local, "validation-first").ConfigureAwait(false);
        bool unmapped = HasUnmappedValidationChangesWithProof(before, first, work, logicalProofs[first]);
        ExportPrivateData(lease, first, local, evidence, "validation-first", limits, token);
        coverage.Add(new(PortabilizationStage.Validating, "FreshBoxLaunch", PortabilizationCoverageState.Verified,
            "The generated root launcher completed normally in the separate clean box."));
        var firstValues = ObservedValueCounters(first, local, persistentStorage);
        if (!firstValues.Valid) return MissingValueProof();
        ValidationResult MissingValueProof()
        {
            coverage.Add(new(PortabilizationStage.Validating, "ExactValuePersistence", PortabilizationCoverageState.Incomplete,
                "The exact generated portable-value frame was missing, changed or invalid; ordinary app/marker continuity was not substituted for value persistence."));
            return new(PortabilizationValidationStatus.Incomplete, coverage.ToImmutable());
        }
        // A harmless private marker goes through the actual PAL data move on the next launch.
        // It does not alter the delivered artifact or an arbitrary application setting schema.
        var persistenceMove = dataTargets.FirstOrDefault();
        var markerStorage = isNative ? Path.Combine(local, "Data") : persistenceMove.Key == null ? null : Path.Combine(local, "Data", persistenceMove.Key);
        if (markerStorage != null)
            await RunTool(robocopy, [seed, markerStorage, markerName,
                "/COPY:DAT", "/R:0", "/W:0", "/NFL", "/NDL", "/NJH", "/NJS"], true).ConfigureAwait(false);
        var firstCounters = ObservedPreferenceCounters(first, local);
        var second = await Launch(local, "validation-second").ConfigureAwait(false);
        unmapped |= HasUnmappedValidationChangesWithProof(before, second, work, logicalProofs[second]);
        ExportPrivateData(lease, second, local, evidence, "validation-second", limits, token);
        var persistencePath = markerStorage == null ? null : Path.Combine(markerStorage, markerName);
        var persisted = persistencePath != null && second.Files.Any(f => f.DeletionState == "Present"
            && f.LogicalPath?.Equals(persistencePath, StringComparison.OrdinalIgnoreCase) == true && f.Sha256.Equals(markerHash, StringComparison.OrdinalIgnoreCase));
        if (persistencePath != null && !persisted) throw new IncompleteCapture("The private PAL data marker did not survive the second launch cycle.");
        var secondValues = ObservedValueCounters(second, local, persistentStorage);
        if (!secondValues.Valid) return MissingValueProof();
        var secondCounters = ObservedPreferenceCounters(second, local);
        var observedPersistence = CounterAdvanced(firstCounters, secondCounters);
        coverage.Add(new(PortabilizationStage.Validating, "SettingsPersistence", persisted && observedPersistence ? PortabilizationCoverageState.Verified : PortabilizationCoverageState.Incomplete,
            persisted && observedPersistence ? "An actual mapped preference launch counter advanced across two launcher exits with unchanged companion preferences; exact private snapshots and a separate move marker were retained."
                : "The data move was observed, but no recognized application preference counter proved settings handoff. Application-specific persistence remains unverified."));
        var relocated = Path.Combine(work, "relocated-package"); CopyTree(builtPackage, relocated, limits, token);
        var relocationData = StageRelocationData(lease, second, local, relocated, Path.Combine(work, "relocation-data-seed"),
            limits, registryReceipts.IsIssued, token);
        WritePrivate(Path.Combine(evidence, "relocation-data-manifest.private.json"), relocationData);
        await RunTool(robocopy, [relocationData.SeedRoot, relocationData.DestinationDataRoot,
            "/E", "/COPY:DAT", "/R:0", "/W:0", "/NFL", "/NDL", "/NJH", "/NJS"], true).ConfigureAwait(false);
        var relocationInput = await Checkpoint(capture, lease, PortabilizationStage.Validating, evidence, "validation-relocation-input", token).ConfigureAwait(false);
        VerifyRelocationData(relocationData, lease, relocationInput, limits, token);
        registryReceipts.PrepareDirectory(relocated);
        var relocatedState = await Launch(relocated, "validation-relocated").ConfigureAwait(false);
        unmapped |= HasUnmappedValidationChangesWithProof(before, relocatedState, work, logicalProofs[relocatedState]);
        ExportPrivateData(lease, relocatedState, relocated, evidence, "validation-relocated", limits, token);
        if (persisted && !relocatedState.Files.Any(f => f.DeletionState == "Present" && f.LogicalPath?.Equals(
                Path.Combine(relocated, "Data", isNative ? "" : persistenceMove.Key ?? throw new IncompleteCapture("The selected data move has no persistent storage key."), markerName), StringComparison.OrdinalIgnoreCase) == true
            && f.Sha256.Equals(markerHash, StringComparison.OrdinalIgnoreCase))) throw new IncompleteCapture("Portable data did not survive relocation.");
        var relocatedValues = ObservedValueCounters(relocatedState, relocated, persistentStorage);
        if (!relocatedValues.Valid) return MissingValueProof();
        var valuePersistence = persistentStorage.Count == 0 || firstValues.Counters.Count == persistentStorage.Count
            && ExactCountersAdvanced(firstValues.Counters, secondValues.Counters) && ExactCountersAdvanced(secondValues.Counters, relocatedValues.Counters);
        if (persistentStorage.Count > 0) coverage.Add(new(PortabilizationStage.Validating, "ExactValuePersistence",
            valuePersistence ? PortabilizationCoverageState.Verified : PortabilizationCoverageState.Incomplete,
            valuePersistence ? "Each exact portable typed value's recognized counter advanced through relaunch and relocation while originals and neighbors were restored."
                : "Private typed portable frames are valid, but their application-specific setting handoff was not established; the result remains limited."));
        var relocationPersistence = observedPersistence && CounterAdvanced(secondCounters, ObservedPreferenceCounters(relocatedState, relocated));
        coverage.Add(new(PortabilizationStage.Validating, "Relocation", relocationPersistence ? PortabilizationCoverageState.Verified : PortabilizationCoverageState.Incomplete,
            relocationPersistence ? "The relocated package advanced its actual mapped preference counter while preserving companion preferences and synthetic state."
                : "The relocated launcher exited, but application setting continuity could not be established."));
        var synthetic = registryKeys.Length > 0 || dataTargets.Length > 0 || exactValues.Count > 0;
        if (exactValues.Count > 0) coverage.Add(new(PortabilizationStage.Validating, "ExactValueRestoration", PortabilizationCoverageState.Verified,
            "Exact original typed synthetic target and every retained neighboring key/value state were checked after each launcher exit; unrelated shared values were not moved as a whole branch."));
        coverage.Add(new(PortabilizationStage.Validating, "SyntheticStateRestoration", synthetic ? PortabilizationCoverageState.Verified : PortabilizationCoverageState.Incomplete,
            synthetic ? "Exact synthetic preexisting file/key state was checked after every clean launcher exit inside the owned box." : "No app-specific data rules were available to exercise restoration."));
        coverage.AddRange(Coverage(relocatedState));
        coverage.Add(new(PortabilizationStage.Validating, "UnmappedRuntimeWrites", unmapped ? PortabilizationCoverageState.Incomplete : PortabilizationCoverageState.Observed,
            unmapped ? "Persistent profile or registry changes outside the declared restoration state remain unresolved; shared integration was not silently turned into portable data."
                : "No additional persistent changes were observed in the retained checkpoints; transient and unobserved paths remain outside this claim."));
        return new(unmapped ? PortabilizationValidationStatus.Incomplete : persisted && synthetic && observedPersistence && relocationPersistence && valuePersistence ? PortabilizationValidationStatus.PassedDeclaredScenarios : PortabilizationValidationStatus.ObservedWithLimits, coverage.ToImmutable());
    }

    internal static async Task<SandboxCaptureCheckpoint> ValidationCheckpointAfterRunAsync(ISandboxCaptureProvider capture,
        SandboxCaptureLease lease, PrivateRunAttempt receipt, SandboxRunOutcome outcome, string evidence, string name,
        string package, PortabilizationLimits limits, CancellationToken token)
    {
        if (name is not ("validation-first" or "validation-second" or "validation-relocated"))
            throw new ArgumentOutOfRangeException(nameof(name));
        // The canonical run receipt is already durable. This extra observation is never assurance.
        if (outcome.ExitCode != 0 || outcome.TimedOut || outcome.ForcedTermination || !outcome.LifetimeComplete)
        {
            var failedName = name + "-failed-outcome";
            void Note(string status, Exception? error = null)
            {
                try { WritePrivate(Path.Combine(evidence, failedName + "-diagnostic.private.json"), new
                {
                    Status = status, CaptureBudgetSeconds = 10, CallerCancellationRequested = token.IsCancellationRequested,
                    ErrorType = Limit(error?.GetType().FullName, 512), Message = Limit(error?.Message, 4096),
                    HResult = error?.HResult, MessageOriginalUnits = error?.Message.Length,
                    Scope = "Failure-only owned checkpoint and known package Data; not runtime qualification."
                }); } catch { /* Secondary evidence failure must not replace the original run rejection. */ }
            }
            if (token.IsCancellationRequested) Note("SkippedCallerCancellation");
            else
            {
                try
                {
                    using var budget = CancellationTokenSource.CreateLinkedTokenSource(token);
                    budget.CancelAfter(TimeSpan.FromSeconds(10));
                    var failed = await Checkpoint(capture, lease, PortabilizationStage.Validating, evidence, failedName, budget.Token).ConfigureAwait(false);
                    ExportPrivateData(lease, failed, package, evidence, failedName, limits, budget.Token);
                    Note("Captured");
                }
                catch (Exception error) { Note("Failed", error); }
            }
        }
        receipt.Require(outcome, "portable launcher validation"); // Preserve the original category and typed facts.
        return await Checkpoint(capture, lease, PortabilizationStage.Validating, evidence, name, token).ConfigureAwait(false);
    }

    private static void ExportPrivateData(SandboxCaptureLease lease, SandboxCaptureCheckpoint checkpoint, string package,
        string evidence, string name, PortabilizationLimits limits, CancellationToken token)
    {
        var data = Path.Combine(package, "Data");
        if (checkpoint.Files.Any(f => f.DeletionState == "Present" && IsBelow(f.LogicalPath, data)))
            ExportPayload(lease, checkpoint, data, Path.Combine(evidence, name + ".private-data"), limits, token);
    }

    private sealed record ValueCounterEvidence(bool Valid, Dictionary<string, long> Counters);
    private static ValueCounterEvidence ObservedValueCounters(SandboxCaptureCheckpoint snapshot, string package, IReadOnlyList<GeneratedValueStorage> storage)
    {
        var counters = new Dictionary<string, long>(StringComparer.Ordinal);
        foreach (var item in storage)
        {
            var logical = Path.GetFullPath(Path.Combine(package, item.CurrentRelativePath.Replace('/', Path.DirectorySeparatorChar)));
            if (!IsBelow(logical, Path.Combine(package, "Data"))) return new(false, counters);
            var files = snapshot.Files.Where(file => file.DeletionState == "Present" && file.LogicalPath?.Equals(logical, StringComparison.OrdinalIgnoreCase) == true).ToArray();
            if (files.Length != 1) return new(false, counters);
            try
            {
                var file = files[0]; using var input = PortabilizationFiles.Open(file.PhysicalPath);
                if (input.Length != file.Bytes || input.Length > 16384) return new(false, counters);
                var bytes = new byte[checked((int)input.Length)]; input.ReadExactly(bytes);
                if (!Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(bytes)).Equals(file.Sha256, StringComparison.OrdinalIgnoreCase)) return new(false, counters);
                using var memory = new MemoryStream(bytes); using var reader = new StreamReader(memory, new UTF8Encoding(false, true), true);
                var document = Core.PortableProfiles.IniDocument.Parse(reader.ReadToEnd());
                if (document.ParseIssues.Count > 0 || document.Nodes.Any(node => node is not Core.PortableProfiles.IniBlankLineNode
                    && node is not Core.PortableProfiles.IniEntryNode && node is not Core.PortableProfiles.IniSectionNode)
                    || document.Sections.Count() != 1 || document.Sections.Any(section => section.Name != "AppWrapValue")
                    || document.AllEntries.Any(entry => entry.Section != "AppWrapValue")) return new(false, counters);
                var fields = document.AllEntries.ToDictionary(entry => entry.Key, entry => entry.Value, StringComparer.Ordinal);
                var value = PortabilizationValueRecipe.ParseCurrent(fields, item.RuleId, item.Rule.Kind);
                if (!value.Present) continue;
                long number;
                if (value.Kind == "REG_DWORD") number = System.Buffers.Binary.BinaryPrimitives.ReadUInt32LittleEndian(value.Data.AsSpan());
                else
                {
                    var text = new UnicodeEncoding(false, false, true).GetString(value.Data.AsSpan());
                    if (text.EndsWith('\0')) text = text[..^1];
                    if (!long.TryParse(text, System.Globalization.NumberStyles.None, System.Globalization.CultureInfo.InvariantCulture, out number)) continue;
                }
                if (number >= 0 && number < long.MaxValue) counters.Add(item.RuleId, number);
            }
            catch (Exception error) when (error is UserInputException or IOException or ArgumentException or OverflowException)
            { return new(false, counters); }
        }
        return new(true, counters);
    }
    private static bool ExactCountersAdvanced(Dictionary<string, long> before, Dictionary<string, long> after) =>
        before.Count == after.Count && before.All(value => after.TryGetValue(value.Key, out var next) && next == value.Value + 1);

    // A closed, observable preference contract is stronger than a package-root marker.
    // Unknown application schemas remain ObservedWithLimits rather than becoming a persistence PASS.
    private sealed record PreferenceCounter(long Count, string CompanionPreferences);
    private static Dictionary<string, PreferenceCounter> ObservedPreferenceCounters(SandboxCaptureCheckpoint snapshot, string package)
    {
        var data = Path.Combine(package, "Data");
        var counters = new Dictionary<string, PreferenceCounter>(StringComparer.OrdinalIgnoreCase);
        foreach (var file in snapshot.Files.Where(f => f.DeletionState == "Present" && f.Bytes <= 16384 && IsBelow(f.LogicalPath, data)
            && Path.GetFileName(f.LogicalPath)?.Equals("settings.ini", StringComparison.OrdinalIgnoreCase) == true))
        {
            var text = PortabilizationFiles.ReadText(file.PhysicalPath, 16384);
            var document = Core.PortableProfiles.IniDocument.Parse(text);
            var values = document.Entries("General").Where(e => e.Key.Equals("LaunchCount", StringComparison.OrdinalIgnoreCase)).ToArray();
            if (document.ParseIssues.Count != 0 || values.Length != 1 || !long.TryParse(values[0].Value,
                System.Globalization.NumberStyles.None, System.Globalization.CultureInfo.InvariantCulture, out var count) || count < 1 || count == long.MaxValue) continue;
            var companion = string.Join("\n", document.AllEntries.Where(e => !ReferenceEquals(e, values[0]))
                .Select(e => e.Section + "\0" + e.Key + "\0" + e.Value));
            counters.Add(Path.GetRelativePath(data, file.LogicalPath!), new(count, companion));
        }
        return counters;
    }
    private static bool CounterAdvanced(Dictionary<string, PreferenceCounter> before, Dictionary<string, PreferenceCounter> after) =>
        before.Count > 0 && before.Count == after.Count && before.All(pair => after.TryGetValue(pair.Key, out var next)
            && next.Count == pair.Value.Count + 1 && next.CompanionPreferences == pair.Value.CompanionPreferences);

    private static bool SameOrNestedKey(string path, string parent) => path.Equals(parent, StringComparison.OrdinalIgnoreCase)
        || path.StartsWith(parent.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase);
    private static bool HasUnmappedValidationChanges(SandboxCaptureCheckpoint before, SandboxCaptureCheckpoint after, string ownedWork)
        => HasUnmappedValidationChangesWithProof(before, after, ownedWork, null);
    private static bool HasUnmappedValidationChangesWithProof(SandboxCaptureCheckpoint before, SandboxCaptureCheckpoint after, string ownedWork, LogicalRestorationProof? proof)
    {
        static string Identity(SandboxCapturedRegistryValue v) => v.LogicalKeyPath.ToUpperInvariant() + "\0" + v.Name.ToUpperInvariant() + "\0" + v.Kind + "\0" + v.View
            + "\0" + v.DeletionState + "\0" + System.Text.Json.JsonSerializer.Serialize(v.Data);
        var registry = before.Registry.Select(Identity).ToHashSet(StringComparer.Ordinal);
        if (after.Registry.Any(v => !registry.Contains(Identity(v)) && proof?.Covers(before, after, v) != true)) return true;
        static string FileIdentity(SandboxCapturedFile f) => f.BoxRelativePath.ToUpperInvariant() + "\0" + f.Sha256.ToUpperInvariant() + "\0" + f.DeletionState;
        var files = before.Files.Select(FileIdentity).ToHashSet(StringComparer.Ordinal);
        var profile = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        return after.Files.Any(f => IsBelow(f.LogicalPath, profile) && !IsBelow(f.LogicalPath, ownedWork)
            && !files.Contains(FileIdentity(f)));
    }
}

using System.Collections.Immutable;
using System.Runtime.ExceptionServices;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;
using AppWrap.Build;
using AppWrap.Build.Audit;
using AppWrap.Build.Pipeline;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;
using AppWrap.Core.PortableProfiles;
using AppWrap.Core.Projects;
using AppWrap.Core.TestHarness;

/// <summary>One explicitly reviewed saved Runtime019 case. Never part of the default suite.</summary>
internal static class PalTransitionTraceChecks
{
    private const string Fixture = "7a6d1c64cd8e46c8959705dd6f5fec29";
    private const string AppName = "AWAutonomy" + Fixture;
    private const string Main = "App/Payload/bin/" + AppName + ".exe";
    private const string ParentMarker = ".appwrap-trace-parent";
    private const string EmptySha256 = "E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855";
    private sealed record Pin(string Path, string Sha256, long Bytes);
    private sealed record Member(string Path, string Sha256, long Bytes);
    private sealed record Tree(string Root, ImmutableArray<Member> Files);
    private sealed record Configuration(int SchemaVersion, string Owner, string WorkRoot, Pin SavedProject,
        Tree Source, Tree Backend, Pin ReadinessInput, Pin Recipe, string ProfileSha256,
        ImmutableDictionary<string, string> AssemblyPins, ImmutableArray<Pin> ExternalTools, ImmutableArray<Pin> GlobalInputs);
    private static readonly JsonSerializerOptions Json = new()
    {
        PropertyNamingPolicy = JsonNamingPolicy.CamelCase, PropertyNameCaseInsensitive = false,
        UnmappedMemberHandling = JsonUnmappedMemberHandling.Disallow, MaxDepth = 16, WriteIndented = true
    };
    private static readonly JsonSerializerOptions CheckpointJson = new() { Converters = { new JsonStringEnumConverter() } };

    internal static async Task<int> RunAsync(string configurationPath, string reviewedSha256, bool trustedOwned,
        CancellationToken cancellationToken = default)
    {
        if (!trustedOwned || !OperatingSystem.IsWindows() || !Environment.Is64BitProcess) throw new UserInputException("Explicit trusted-owned x64 Windows execution is required.");
        var configurationBytes = ReadPin(new(configurationPath, reviewedSha256, Length(configurationPath)), 4 * 1024 * 1024);
        RejectDuplicateProperties(configurationBytes);
        var cfg = JsonSerializer.Deserialize<Configuration>(configurationBytes, Json) ?? throw new IOException("Missing trace configuration.");
        ValidateConfiguration(cfg);
        VerifyInputs(cfg); // No compiler, box, output or directory creation before complete input review.
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        deadline.CancelAfter(TimeSpan.FromSeconds(600)); var token = deadline.Token;
        var root = cfg.WorkRoot;
        PortabilizationFiles.CreateNewDirectory(root);
        WriteNew(Path.Combine(root, "owner.json"), new { schemaVersion = 1, cfg.Owner, configurationSha256 = reviewedSha256 });
        var evidence = Path.Combine(root, "private-evidence"); Directory.CreateDirectory(evidence);
        var backend = Path.Combine(root, "backend");
        var state = Path.Combine(root, "state");
        var source = Path.Combine(root, "source");
        var validationWork = Path.Combine(root, "validation");
        SandboxCaptureLease? lease = null;
        var provider = new SandboxieProvider();
        CleanupOutcome? cleanup = null;
        PortabilizationService.ValidationResult? validation = null;
        Exception? primary = null;
        BuildResult? artifact = null;
        PalRegistryTransitionTrace.TracePatch? patch = null;
        var traces = new List<object>();
        var markers = new List<object>();
        var receiptIdentities = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        var secondary = new List<string>();
        bool traceComplete = false;
        try
        {
            CopyTree(cfg.Backend, Path.Combine(backend, "third_party"), token);
            patch = PalRegistryTransitionTrace.Apply(Path.Combine(backend, "third_party", "pal"), cfg.Owner, reviewedSha256);
            CopyTree(cfg.Source, source, token);
            Directory.CreateDirectory(validationWork);
            var saved = ProjectSession.OpenFile(cfg.SavedProject.Path);
            ValidateSaved(saved, cfg);
            // Trust is a new explicit review of this pinned source, never a saved approval or imported plan.
            saved.ApproveRuntimeSource(PafLayout.LauncherCustomPath, "launcher");
            var original = saved.CreateSnapshot();
            var project = original.Project;
            project.Authoring!.SourceFolder = source;
            project.Authoring.Targets = [OutputMode.PafPackage];
            project.Authoring.SelectedOutput = OutputMode.PafPackage;
            var output = Path.Combine(root, "output", "package");
            Directory.CreateDirectory(Path.GetDirectoryName(output)!);
            project.Authoring.OutputPaths = new() { [OutputMode.PafPackage] = output };
            // Keep null/default scratch semantics and all saved metadata/rules/documents intact.
            var snapshot = new ProjectSnapshot(Path.Combine(root, "project"), project, original.Documents, original.Approvals);
            var limits = new PortabilizationLimits(ExerciseTimeoutSeconds: 12, TotalTimeoutSeconds: 600);
            var request = new PortabilizationRequest(cfg.ReadinessInput.Path, Path.Combine(root, "unused-plan-output"),
                RecipePath: cfg.Recipe.Path, Limits: limits, AppName: AppName, AppVersion: "1.0.0.0", SourceSha256: cfg.ReadinessInput.Sha256);
            var readinessPlan = await new PortabilizationService(backend, state, provider).PlanAsync(request, token).ConfigureAwait(false);
            if (!readinessPlan.CanExecute || readinessPlan.InputFamily != PortabilizationInputFamily.InnoSetup)
                throw new IOException("Canonical saved-case readiness failed: " + string.Join(",", readinessPlan.Decisions.Where(d => d.Blocking).Select(d => d.Code)));
            foreach (var tool in readinessPlan.Tools)
            {
                if (InputRules.IsWithin(tool.Path, backend)) continue;
                if (!cfg.ExternalTools.Any(pin => Same(pin.Path, tool.Path) && Equal(pin.Sha256, tool.Sha256))) throw new IOException("An external readiness tool lacks its reviewed pin.");
            }
            var buildPlan = await new BuildPlanningService(backend, state).CreatePlanAsync(snapshot, token).ConfigureAwait(false);
            if (!buildPlan.CanBuild) throw new IOException("Canonical saved-case build planning failed: " + string.Join("; ", buildPlan.Diagnostics.Select(d => d.Message)));
            WriteNew(Path.Combine(evidence, "build-plan.private.json"), new { buildPlan.Plan!.PlanHash, savedRevision = original.Revision, diagnosticRevision = snapshot.Revision, patch.ManifestPath });
            var built = await new BuildService(backend, state).ExecutePlanAsync(buildPlan.Plan!, [], token).ConfigureAwait(false);
            if (built.Count != 1 || !Same(built[0].OutputPath, output)) throw new IOException("The one requested diagnostic build result was not returned.");
            artifact = built[0];
            var launchers = Directory.GetFiles(output, "*.exe", SearchOption.TopDirectoryOnly);
            if (launchers.Length != 1) throw new IOException("Expected one freshly compiled diagnostic launcher.");
            var launcherPin = Observe(launchers[0], 16 * 1024 * 1024);
            // Bind the actual compiler output before a single application launch, with no guessed executable hash.
            WriteNew(Path.Combine(evidence, "compiled-launcher.private.json"), new { artifact, launcher = launcherPin, patch, configurationSha256 = reviewedSha256 });
            _ = ReadPin(launcherPin, 16 * 1024 * 1024);
            var traceParent = Within(output, patch.RelativeTraceDirectory);
            EnsureAbsent(traceParent); Directory.CreateDirectory(traceParent); InputRules.SafePath(traceParent);
            // Canonical CopyTree materializes file parents, not empty directories. This inert marker
            // is only in this newly compiled diagnostic package; it is never a trace or restoration proof.
            WriteBytes(Path.Combine(traceParent, ParentMarker), []);
            _ = ReadPin(new(Path.Combine(traceParent, ParentMarker), EmptySha256, 0), 0);
            if (!provider.InspectCapture().Available) throw new IOException("The current capture provider is unavailable.");
            VerifyExternal(cfg);
            var compiledProfile = buildPlan.Plan!.Inputs.Single(input => input.Mode == OutputMode.PafPackage).Profile
                ?? throw new IOException("The canonical built diagnostic profile is absent.");
            var synthesis = new IsolatedProfileSynthesis(compiledProfile, [], []);
            lease = await provider.OpenCaptureAsync(ValidationRegistryMetadata.Box(Path.Combine(root, "box"), synthesis, null, null), limits, token).ConfigureAwait(false);
            var fileRoot = OwnedRoot(lease);
            var temporary = Path.Combine(fileRoot, "Temp"); InputRules.SafePath(temporary); Directory.CreateDirectory(temporary);
            var environment = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase) { ["TEMP"] = temporary, ["TMP"] = temporary };
            validation = await PortabilizationService.ValidatePackage(provider, lease, output, synthesis,
                new PortabilizationMetadata(AppName, "1.0.0.0"), Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
                environment, ["--fixture-run", Fixture], validationWork, evidence, limits,
                new PortabilizationService.PrivateRunContext(evidence), readinessPlan.Tools, token,
                compilerInputs: buildPlan.Plan!.InputIdentities.ToImmutableArray()).ConfigureAwait(false);
        }
        catch (Exception error) { primary = error; }
        finally
        {
            // Retain ONLY exact issued trace files, while the same positively owned lease still exists.
            if (lease != null)
            {
                try
                {
                    using var captureDeadline = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
                    captureDeadline.CancelAfter(TimeSpan.FromSeconds(10));
                    var captureToken = captureDeadline.Token;
                    captureToken.ThrowIfCancellationRequested();
                    var captured = await provider.CaptureAsync(lease, PortabilizationStage.Validating, captureToken).ConfigureAwait(false);
                    if (captured.LeaseId != lease.LeaseId || captured.BoxName != lease.BoxName || captured.Roots != lease.Roots || !captured.Quiescent)
                        throw new IOException("The final trace checkpoint is not the same quiescent owned lease.");
                    WriteNew(Path.Combine(evidence, "trace-checkpoint.private.json"), captured);
                    var patchValue = patch ?? throw new IOException("Trace patch identity is unavailable.");
                    var issued = new[] { "validate-package", "relocated-package" }.Select(name => Within(Path.Combine(validationWork, name), patchValue.RelativeTraceDirectory)).ToArray();
                    foreach (var parent in issued.Where(Directory.Exists))
                    {
                        // Read only the exact harness-created host marker; trace data itself MUST come
                        // from the provider checkpoint below, never from a host-file fallback.
                        var marker = Path.Combine(parent, ParentMarker);
                        _ = ReadPin(new(marker, EmptySha256, 0), 0);
                        markers.Add(new { path = marker, bytes = 0, sha256 = EmptySha256 });
                    }
                    var counts = new int[2];
                    var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                    var chronology = ReadChronology(evidence, lease, captured.CapturedAt, issued);
                    foreach (var file in captured.Files.Where(file => file.LogicalPath != null && issued.Any(parent => InputRules.IsWithin(file.LogicalPath!, parent))))
                    {
                        if (!issued.Any(parent => Same(Path.GetDirectoryName(file.LogicalPath!)!, parent)) || file.DeletionState != "Present"
                            || !seen.Add(file.LogicalPath!) || !InputRules.IsWithin(file.PhysicalPath, OwnedRoot(lease)))
                            throw new IOException("The bounded trace receipt identity is invalid.");
                        if (Path.GetFileName(file.LogicalPath) == ParentMarker)
                        {
                            _ = ReadPin(new(file.PhysicalPath, EmptySha256, 0), 0);
                            if (file.Bytes != 0 || !Equal(file.Sha256, EmptySha256)) throw new IOException("The issued trace marker changed.");
                            continue;
                        }
                        var parentIndex = Array.FindIndex(issued, parent => Same(Path.GetDirectoryName(file.LogicalPath!)!, parent));
                        if (!string.Equals(Path.GetExtension(file.LogicalPath), ".tmp", StringComparison.OrdinalIgnoreCase)
                            || ++counts[parentIndex] > (parentIndex == 0 ? 2 : 3) || file.Bytes is < 1 or > 65536)
                            throw new IOException("The issued trace file kind, count or size is invalid.");
                        var bytes = ReadPin(new(file.PhysicalPath, file.Sha256, file.Bytes), 65536);
                        var summary = PalRegistryTransitionTrace.ValidateReceipt(bytes, patchValue);
                        var identity = Path.GetFileName(file.LogicalPath)!;
                        var copiedReceipt = receiptIdentities.TryGetValue(identity, out var previousHash);
                        if (copiedReceipt && !Equal(previousHash!, file.Sha256)) throw new IOException("A copied trace identity changed.");
                        var origin = chronology.FirstOrDefault(item => item.Files.Any(known => string.Equals(Path.GetFileName(known.LogicalPath), identity, StringComparison.OrdinalIgnoreCase)
                            && known.Bytes == file.Bytes && Equal(known.Sha256, file.Sha256)));
                        if (origin == null) throw new IOException("A trace file has no matching canonical launch/checkpoint chronology.");
                        receiptIdentities[identity] = file.Sha256;
                        if (receiptIdentities.Count > 3) throw new IOException("More trace identities than the three canonical launches were captured.");
                        var privatePath = Path.Combine(evidence, "trace-" + traces.Count.ToString("D2") + ".private.txt");
                        WriteBytes(privatePath, bytes);
                        traces.Add(new { file.LogicalPath, file.Sha256, file.Bytes, privatePath, copiedReceipt, summary, origin.Phase, origin.CheckpointSha256, origin.RunReceiptSha256, origin.RunUtc, origin.CapturedAt });
                        if (!summary.Complete) throw new IOException("An owned transition trace is incomplete: " + summary.FailureReason);
                    }
                    traceComplete = receiptIdentities.Count > 0;
                }
                catch (Exception error) { secondary.Add("Trace retention: " + error.GetType().Name + ": " + Bounded(error.Message)); }
                try { cleanup = await provider.CloseCaptureAsync(lease, CancellationToken.None).ConfigureAwait(false); }
                catch (Exception error) { secondary.Add("Close: " + error.GetType().Name + ": " + Bounded(error.Message)); }
            }
            try { VerifyInputs(cfg); }
            catch (Exception error) { secondary.Add("Input recheck: " + error.GetType().Name + ": " + Bounded(error.Message)); }
            try
            {
                WriteNew(Path.Combine(evidence, "result.private.json"), new
                {
                    schemaVersion = 1, cfg.Owner, configurationSha256 = reviewedSha256, artifact, validation, traces, markers,
                    distinctTraceReceipts = receiptIdentities.Count,
                    traceComplete, cleanup, secondary, failure = primary == null ? null : new { type = primary.GetType().FullName, message = Bounded(primary.Message), detail = Bounded(primary.ToString()) },
                    qualification = "Diagnostic observations only. Original full typed restoration gates remain authoritative."
                });
            }
            catch when (primary != null) { /* The original validation/compiler failure remains primary. */ }
        }
        if (primary != null) ExceptionDispatchInfo.Capture(primary).Throw();
        return validation?.Status == PortabilizationValidationStatus.PassedDeclaredScenarios && traceComplete && receiptIdentities.Count == 3 && cleanup?.Status == "Removed" && secondary.Count == 0 ? 0 : 4;
    }

    private static void ValidateConfiguration(Configuration cfg)
    {
        if (cfg.SchemaVersion != 1 || !Guid.TryParseExact(cfg.Owner, "N", out _) || cfg.Owner != cfg.Owner.ToLowerInvariant()
            || !Same(cfg.WorkRoot, Path.Combine(Path.GetTempPath(), "awt-" + cfg.Owner[..10])) || cfg.WorkRoot.Length > 110)
            throw new IOException("Use the exact new short saved-case workspace namespace.");
        EnsureAbsent(cfg.WorkRoot); InputRules.SafePath(cfg.WorkRoot);
        var savedRoot = Path.Combine(Path.GetTempPath(), "awr-99e535fda9", "inno-portable");
        if (!Same(cfg.SavedProject.Path, Path.Combine(savedRoot, "project", ProjectStore.FileName))
            || !Same(cfg.Source.Root, Path.Combine(savedRoot, "application-source"))
            || !Path.GetFileName(cfg.Backend.Root).Equals("third_party", StringComparison.OrdinalIgnoreCase)
            || !Sha(cfg.ProfileSha256) || cfg.AssemblyPins == null || cfg.ExternalTools.IsDefaultOrEmpty || cfg.GlobalInputs.Length != 2)
            throw new IOException("This command accepts only the reviewed saved Runtime019 case and current tool identities.");
    }
    private sealed record TraceChronology(string Phase, string CheckpointSha256, string RunReceiptSha256,
        DateTimeOffset RunUtc, DateTimeOffset CapturedAt, IReadOnlyList<SandboxCapturedFile> Files);
    private static List<TraceChronology> ReadChronology(string evidence, SandboxCaptureLease lease, DateTimeOffset finalTime, string[] issued)
    {
        var runs = Directory.GetFiles(evidence, "run-*-ValidationLaunch.outcome.private.json", SearchOption.TopDirectoryOnly).Order(StringComparer.Ordinal).ToArray();
        if (runs.Length > 3) throw new IOException("More canonical launch receipts than the three saved-case launches.");
        var result = new List<TraceChronology>(); DateTimeOffset previous = DateTimeOffset.MinValue;
        foreach (var (phase, index) in new[] { ("validation-first", 0), ("validation-second", 1), ("validation-relocated", 2) })
        {
            var paths = new[] { Path.Combine(evidence, phase + ".private.json"), Path.Combine(evidence, phase + "-failed-outcome.private.json") }.Where(File.Exists).ToArray();
            if (paths.Length == 0) continue;
            if (paths.Length != 1 || runs.Length <= index) throw new IOException("Canonical checkpoint/launch receipt pairing is incomplete.");
            var checkpointPin = Observe(paths[0], 16 * 1024 * 1024);
            // Production checkpoints use default PascalCase JSON. Keep its original typed schema.
            var checkpoint = JsonSerializer.Deserialize<SandboxCaptureCheckpoint>(ReadPin(checkpointPin, 16 * 1024 * 1024), CheckpointJson) ?? throw new IOException("Missing canonical checkpoint.");
            var runPin = Observe(runs[index], 512 * 1024);
            using var run = JsonDocument.Parse(ReadPin(runPin, 512 * 1024));
            var record = run.RootElement;
            var runUtc = record.GetProperty("Utc").GetDateTimeOffset();
            if (record.GetProperty("Action").GetString() != "ValidationLaunch" || record.GetProperty("Phase").GetString() != "Validating"
                || checkpoint.LeaseId != lease.LeaseId || checkpoint.BoxName != lease.BoxName || checkpoint.Roots != lease.Roots
                || checkpoint.Stage != PortabilizationStage.Validating || runUtc < previous || runUtc > checkpoint.CapturedAt || checkpoint.CapturedAt > finalTime)
                throw new IOException("Canonical trace chronology does not belong to the same ordered owned validation.");
            previous = checkpoint.CapturedAt;
            result.Add(new(phase, checkpointPin.Sha256, runPin.Sha256, runUtc, checkpoint.CapturedAt,
                checkpoint.Files.Where(file => file.DeletionState == "Present" && file.LogicalPath != null
                    && issued.Any(parent => Same(Path.GetDirectoryName(file.LogicalPath)!, parent))
                    && Path.GetExtension(file.LogicalPath).Equals(".tmp", StringComparison.OrdinalIgnoreCase)).ToArray()));
        }
        return result;
    }
    private static void ValidateSaved(ProjectSession saved, Configuration cfg)
    {
        if (saved.Project.Name != AppName || saved.Authoring.AppVersion != "1.0.0.0" || saved.Authoring.MainExecutable != Main
            || saved.Authoring.SourceKind != ProjectSourceKind.ExistingPafProject || saved.Authoring.PortableExecutionKind != PortableExecutionKind.Pal
            || saved.Authoring.ScratchRoot != null || saved.Project.IconPath != null || saved.Project.SidebarImagePath != null
            || !Same(saved.SourceRoot, cfg.Source.Root) || !Equal(TextHash(saved.Authoring.PortableProfileJson ?? ""), cfg.ProfileSha256))
            throw new IOException("The saved fixture profile or operational identity changed.");
        using var recipe = JsonDocument.Parse(ReadPin(cfg.Recipe, 1024 * 1024));
        if (!recipe.RootElement.GetProperty("exerciseArguments").EnumerateArray().Select(item => item.GetString()).SequenceEqual(new[] { "--fixture-run", Fixture }))
            throw new IOException("The fixed fixture exercise vector changed.");
    }
    private static void VerifyInputs(Configuration cfg)
    {
        foreach (var name in new[] { "AppWrap.Tests.dll", "AppWrap.Build.dll", "AppWrap.Core.dll", "AppWrap.Generators.dll" })
            if (!cfg.AssemblyPins.TryGetValue(name, out var expected) || !Equal(PortabilizationFiles.Hash(Path.Combine(AppContext.BaseDirectory, name), 64 * 1024 * 1024, default), expected))
                throw new IOException("A running qualification assembly differs from its reviewed identity.");
        if (cfg.AssemblyPins.Count != 4) throw new IOException("Unexpected qualification assembly roles.");
        _ = ReadPin(cfg.SavedProject, 4 * 1024 * 1024); _ = ReadPin(cfg.ReadinessInput, 64 * 1024 * 1024); _ = ReadPin(cfg.Recipe, 1024 * 1024);
        VerifyTree(cfg.Source); VerifyTree(cfg.Backend); VerifyExternal(cfg);
    }
    private static void VerifyExternal(Configuration cfg)
    { foreach (var pin in cfg.ExternalTools.Concat(cfg.GlobalInputs)) _ = ReadPin(pin, 64 * 1024 * 1024); }
    private static void VerifyTree(Tree tree)
    {
        if (tree.Files.IsDefaultOrEmpty || tree.Files.Length > 10000) throw new IOException("Invalid bounded tree inventory.");
        var actual = Enumerate(tree.Root).Take(10001).Select(file => Path.GetRelativePath(tree.Root, file).Replace('\\', '/')).Order(StringComparer.Ordinal).ToArray();
        var expected = tree.Files.Select(file => file.Path).Order(StringComparer.Ordinal).ToArray();
        if (!actual.SequenceEqual(expected, StringComparer.Ordinal) || expected.Distinct(StringComparer.OrdinalIgnoreCase).Count() != expected.Length)
            throw new IOException("The complete tree inventory changed or collides.");
        long total = 0;
        foreach (var file in tree.Files)
        { total = checked(total + file.Bytes); if (file.Bytes < 0 || total > 512 * 1024 * 1024L) throw new IOException("Tree budget exceeded."); _ = ReadPin(new(Within(tree.Root, file.Path), file.Sha256, file.Bytes), 64 * 1024 * 1024); }
    }
    private static void CopyTree(Tree tree, string destination, CancellationToken token)
    {
        EnsureAbsent(destination); Directory.CreateDirectory(destination);
        foreach (var file in tree.Files)
        {
            token.ThrowIfCancellationRequested(); var bytes = ReadPin(new(Within(tree.Root, file.Path), file.Sha256, file.Bytes), 64 * 1024 * 1024);
            var path = Within(destination, file.Path); Directory.CreateDirectory(Path.GetDirectoryName(path)!); WriteBytes(path, bytes);
        }
    }
    private static IEnumerable<string> Enumerate(string root)
    {
        var pending = new Stack<(string Path, int Depth)>(); pending.Push((root, 0)); int entries = 0;
        while (pending.TryPop(out var directory))
        {
            if (directory.Depth > 32) throw new IOException("Tree depth exceeded."); InputRules.SafePath(directory.Path);
            foreach (var path in Directory.EnumerateFileSystemEntries(directory.Path))
            {
                if (++entries > 20000) throw new IOException("Tree entry budget exceeded.");
                InputRules.SafePath(path);
                if (Directory.Exists(path)) pending.Push((path, directory.Depth + 1)); else yield return path;
            }
        }
    }
    private static byte[] ReadPin(Pin pin, int limit)
    {
        if (!Sha(pin.Sha256) || pin.Bytes < 0 || pin.Bytes > limit) throw new IOException("Invalid bounded file pin.");
        using var stream = PortabilizationFiles.Open(pin.Path);
        if (stream.Length != pin.Bytes) throw new IOException("Pinned file length changed.");
        var bytes = new byte[checked((int)stream.Length)]; stream.ReadExactly(bytes);
        if (stream.ReadByte() != -1 || !Equal(Convert.ToHexString(SHA256.HashData(bytes)), pin.Sha256)) throw new IOException("Pinned file content changed.");
        return bytes;
    }
    private static Pin Observe(string path, int limit)
    { var bytes = ReadPin(new(path, PortabilizationFiles.Hash(path, limit, default), Length(path)), limit); return new(path, Convert.ToHexString(SHA256.HashData(bytes)), bytes.Length); }
    private static long Length(string path) { using var stream = PortabilizationFiles.Open(path); return stream.Length; }
    private static string Within(string root, string relative)
    {
        if (string.IsNullOrWhiteSpace(relative) || relative.Contains('\\') || relative.Split('/').Any(part => part.Length == 0 || part is "." or ".." || part.Contains(':')) || Path.IsPathRooted(relative)) throw new IOException("Use one canonical relative inventory path.");
        var path = Path.GetFullPath(Path.Combine(root, relative)); if (!InputRules.IsWithin(path, root)) throw new IOException("Path escaped its owner."); InputRules.SafePath(path); return path;
    }
    private static string OwnedRoot(SandboxCaptureLease lease) => Path.IsPathFullyQualified(lease.Roots.FileRoot) ? Path.GetFullPath(lease.Roots.FileRoot) : PortabilizationSandboxNative.DosPath(lease.Roots.FileRoot);
    private static void EnsureAbsent(string path) { InputRules.SafePath(path); if (File.Exists(path) || Directory.Exists(path)) throw new IOException("The issued diagnostic destination is occupied."); }
    private static bool Same(string left, string right) => Path.GetFullPath(left).TrimEnd('\\', '/').Equals(Path.GetFullPath(right).TrimEnd('\\', '/'), StringComparison.OrdinalIgnoreCase);
    private static bool Equal(string left, string right) => left.Equals(right, StringComparison.OrdinalIgnoreCase);
    private static bool Sha(string value) => value != null && value.Length == 64 && value.All(char.IsAsciiHexDigit);
    private static string TextHash(string text) => Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(text)));
    private static string Bounded(string text) => text.Length <= 8192 ? text : text[..(char.IsHighSurrogate(text[8191]) ? 8191 : 8192)];
    private static void WriteNew(string path, object value) => WriteBytes(path, JsonSerializer.SerializeToUtf8Bytes(value, Json));
    private static void WriteBytes(string path, byte[] bytes)
    { InputRules.SafePath(path); using var stream = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.Read); stream.Write(bytes); stream.Flush(true); }
    private static void RejectDuplicateProperties(byte[] bytes)
    {
        using var document = JsonDocument.Parse(bytes, new() { MaxDepth = 16 }); Walk(document.RootElement);
        static void Walk(JsonElement element)
        {
            if (element.ValueKind == JsonValueKind.Object)
            { var keys = new HashSet<string>(StringComparer.Ordinal); foreach (var property in element.EnumerateObject()) { if (!keys.Add(property.Name)) throw new IOException("Duplicate configuration property."); Walk(property.Value); } }
            else if (element.ValueKind == JsonValueKind.Array) foreach (var item in element.EnumerateArray()) Walk(item);
        }
    }
}

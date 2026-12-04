using System.Collections.Immutable;
using System.Diagnostics;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using AppWrap.Build.Pipeline;
using AppWrap.Core;
using AppWrap.Core.Audit;
using AppWrap.Core.Pipeline;

namespace AppWrap.Build.Audit;

/// <summary>One canonical offline coordinator shared by GUI and CLI. Construction starts no work.</summary>
public sealed partial class PortabilizationService(string baseDirectory, string stateDirectory, ISandboxProvider? sandbox = null) : IPortabilizationService
{
    private readonly ISandboxProvider provider = sandbox ?? new SandboxieProvider();
    private readonly Dictionary<Guid, PreparedPlan> plans = [];
    private readonly SemaphoreSlim execution = new(1, 1);
    private sealed record Recipe(ImmutableArray<string> InstallerArguments, ImmutableArray<string> ExerciseArguments,
        string? LaunchExecutable, string? HelpArgument, string? HelpReason, NativePortabilityCandidate? NativeCandidate,
        ImmutableArray<PortabilizationValueRule> ValueRules);
    private sealed record PreparedPlan(PortabilizationPlan Plan, Recipe Recipe, string? RecipeHash,
        string Parent, DateTime ParentCreatedUtc, ImmutableArray<PortabilizationToolIdentity> Tools, string WorkRoot, string VirtualInstall)
    {
        internal MsiExtractorSnapshot? MsiExtractor { get; init; }
    }

    public Task<PortabilizationPlan> PlanAsync(PortabilizationRequest request, CancellationToken cancellationToken = default) =>
        Task.Run(() => PlanCore(request, cancellationToken), cancellationToken);

    private PortabilizationPlan PlanCore(PortabilizationRequest request, CancellationToken token)
    {
        ArgumentNullException.ThrowIfNull(request);
        token.ThrowIfCancellationRequested();
        if (request.InstallerArguments.IsDefault) throw new UserInputException("Supply an initialized installer argument vector.");
        var limits = request.Limits is null ? new PortabilizationLimits() : request.Limits with { };
        ValidateLimits(limits);
        var frozen = request with { SourcePath = Path.GetFullPath(request.SourcePath), DestinationFolder = Path.GetFullPath(request.DestinationFolder),
            Limits = limits, InstallerArguments = request.InstallerArguments.ToArray().ToImmutableArray(),
            NativeOverride = FreezeNative(request.NativeOverride, token), ValueRules = FreezeValueRules(request.ValueRules),
            RecipePath = request.RecipePath is null ? null : Path.GetFullPath(request.RecipePath) };
        var decisions = ImmutableArray.CreateBuilder<PortabilizationDecision>();
        if (!frozen.Offline) decisions.Add(new("OfflineRequired", "This workflow requires offline isolated execution."));
        if (frozen.Target is not (OutputMode.PafPackage or OutputMode.PortableApps)) decisions.Add(new("UnsupportedTarget", "Choose a portable folder or PortableApps installer output."));
        InputRules.SafePath(frozen.SourcePath); InputRules.SafePath(frozen.DestinationFolder);
        if (Directory.Exists(frozen.DestinationFolder) || File.Exists(frozen.DestinationFolder)) decisions.Add(new("OutputOccupied", "Choose a new destination; existing files are never adopted or replaced."));
        var parent = Path.GetDirectoryName(frozen.DestinationFolder)!;
        if (!Directory.Exists(parent)) decisions.Add(new("OutputParentMissing", "Choose an existing local destination parent."));
        if (!File.Exists(frozen.SourcePath)) decisions.Add(new("SourceMissing", "Choose a local input file that still exists."));
        var sourceHash = File.Exists(frozen.SourcePath) ? PortabilizationFiles.Hash(frozen.SourcePath, limits.MaxSourceBytes, token) : "";
        if (frozen.SourceSha256 != null && !frozen.SourceSha256.Equals(sourceHash, StringComparison.OrdinalIgnoreCase)) decisions.Add(new("SourceIdentityMismatch", "The input differs from the supplied SHA-256."));
        var recipe = ReadRecipe(frozen.RecipePath, out var recipeHash);
        recipe = recipe with { NativeCandidate = FreezeNative(frozen.NativeOverride ?? recipe.NativeCandidate, token),
            ValueRules = frozen.ValueRules.Length > 0 ? frozen.ValueRules : FreezeValueRules(recipe.ValueRules) };
        ValidateArguments(frozen.InstallerArguments); ValidateArguments(recipe.InstallerArguments); ValidateArguments(recipe.ExerciseArguments);
        if (frozen.InstallerArguments.Length > 0) recipe = recipe with { InstallerArguments = frozen.InstallerArguments };
        if (frozen.LaunchExecutable != null) recipe = recipe with { LaunchExecutable = frozen.LaunchExecutable };
        if (recipe.LaunchExecutable != null) ValidateRelativeExecutable(recipe.LaunchExecutable);
        var extension = Path.GetExtension(frozen.SourcePath).ToLowerInvariant();
        var family = extension switch { ".msi" => PortabilizationInputFamily.Msi, ".zip" or ".7z" => PortabilizationInputFamily.PortableArchive, _ => PortabilizationInputFamily.Unknown };
        if (extension == ".exe" && File.Exists(frozen.SourcePath))
            family = StaticAuditor.DetectExeFamily(frozen.SourcePath) switch
            { StaticAuditor.InstallerFamily.InnoSetup => PortabilizationInputFamily.InnoSetup, StaticAuditor.InstallerFamily.Nsis => PortabilizationInputFamily.Nsis, _ => PortabilizationInputFamily.Unknown };
        if (extension is not (".exe" or ".msi" or ".zip" or ".7z")) decisions.Add(new("UnsupportedSource", "Choose a full EXE installer, MSI, ZIP or 7z archive."));
        var readiness = provider is ISandboxCaptureProvider capture ? capture.InspectCapture()
            : new SandboxCaptureReadiness(false, "A supported isolated capture provider is required; there is no host execution fallback.", []);
        if (!readiness.Available) decisions.Add(new("SandboxUnavailable", readiness.Summary));
        var tools = ImmutableArray.CreateBuilder<PortabilizationToolIdentity>();
        tools.AddRange(readiness.Tools);
        try
        {
            foreach (var tool in AppWrap.Build.Pipeline.BoxedRegistryTools.Qualify(token))
                tools.Add(new("RegistryExport/" + tool.View, tool.Path, tool.Sha256, tool.View));
        }
        catch (IOException) { decisions.Add(new("RegistryExportToolsUnavailable", "Both explicit OS registry exporter architectures must be qualified before isolated restoration validation.")); }
        if (recipe.NativeCandidate is { } native)
            tools.Add(new("NativeDocumentation", native.DocumentationReference, native.DocumentationSha256, "local reviewed evidence"));
        foreach (var name in new[] { "msiexec.exe", "reg.exe", "robocopy.exe" })
        {
            var path = Path.Combine(Environment.SystemDirectory, name);
            if (File.Exists(path)) tools.Add(new("ValidationTool", path, PortabilizationFiles.Hash(path, 64 * 1024 * 1024, token), FileVersionInfo.GetVersionInfo(path).FileVersion ?? "unknown"));
            else decisions.Add(new("ValidationToolMissing", "A required built-in Windows validation tool is unavailable."));
        }
        foreach (var entry in EngineBackend.Locate(baseDirectory).Executables)
            tools.Add(new(entry.Key.ToString(), entry.Value, PortabilizationFiles.Hash(entry.Value, 64 * 1024 * 1024, token), FileVersionInfo.GetVersionInfo(entry.Value).FileVersion ?? "unknown"));
        foreach (var relative in new[] { "third_party/pal/App/NSIS/makensis.exe", "third_party/portableapps/AppWrapPackagingBuilder.exe" })
        {
            var path = Path.Combine(baseDirectory, relative);
            if (File.Exists(path)) tools.Add(new("BuildTool", path, PortabilizationFiles.Hash(path, 64 * 1024 * 1024, token), FileVersionInfo.GetVersionInfo(path).FileVersion ?? "unknown"));
            else decisions.Add(new("BuildToolMissing", "Use a complete AppWrap distribution with the pinned offline build tools."));
        }
        if (!tools.Any(t => t.Role == ExtractionEngineKind.SevenZip.ToString())) decisions.Add(new("ExtractorMissing", "The prepared offline 7-Zip extractor is required."));
        MsiExtractorSnapshot? msiExtractor = null;
        if (family == PortabilizationInputFamily.Msi)
        {
            decisions.Add(new("MsiPayloadExtractionOnly", "Extract MSI payload files inside the owned box; Windows Installer, custom actions, services, shortcuts and setup configuration are not executed.", false));
            if (recipe.InstallerArguments.Length > 0)
                decisions.Add(new("MsiInstallerArgumentsUnsupported", "MSI payload extraction cannot apply installer switches, properties or transforms. Supply an MSI that works without installer actions and leave installer arguments empty."));
            var available = EngineBackend.Locate(baseDirectory);
            if (!EnginePlanner.PlanMsi(available.Executables.Keys.ToArray()).HasEngine)
                decisions.Add(new("MsiExtractorMissing", "The prepared offline lessMSI extractor is required for MSI payload conversion."));
            else
            {
                try
                {
                    msiExtractor = MsiExtractorCohort.Capture(Path.Combine(EngineBackend.Root(baseDirectory), EngineBackend.FolderName(ExtractionEngineKind.LessMsi)), token);
                    foreach (var file in msiExtractor.Files)
                        tools.Add(new("MsiExtractorFile/" + file.RelativePath, Path.Combine(msiExtractor.Root, file.RelativePath.Replace('/', Path.DirectorySeparatorChar)), file.Sha256, "prepared lessMSI cohort"));
                }
                catch (Exception error) when (error is IOException or UnauthorizedAccessException or UserInputException or System.ComponentModel.Win32Exception)
                { decisions.Add(new("MsiExtractorUnavailable", "The complete prepared lessMSI cohort could not be pinned within its file, path and byte limits. Review offline tool readiness.")); }
            }
        }
        IReadOnlyDictionary<string, string>? properties = null;
        if (family == PortabilizationInputFamily.Msi && File.Exists(frozen.SourcePath)) properties = new WindowsMsiReader().ReadProperties(frozen.SourcePath);
        var metadata = PortabilizationMetadataInference.Infer(frozen, properties);
        var id = Guid.NewGuid();
        var workRoot = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Temp", "awp-" + id.ToString("N")[..10]);
        var virtualInstall = @"C:\AppWrapCapture\" + id.ToString("N"); // Logical boxed destination only; never created on the host.
        var privateSource = Path.Combine(workRoot, "input" + extension);
        var command = family != PortabilizationInputFamily.Msi && (family is PortabilizationInputFamily.InnoSetup or PortabilizationInputFamily.Nsis || recipe.InstallerArguments.Length > 0)
            ? InstallerCommand(family, recipe.InstallerArguments, privateSource, virtualInstall) : (Executable: "", Arguments: (IReadOnlyList<string>)[]);
        if (family == PortabilizationInputFamily.Msi)
            command = (tools.FirstOrDefault(tool => tool.Role == ExtractionEngineKind.LessMsi.ToString())?.Path ?? "", EngineBackend.LessMsiArguments(privateSource, virtualInstall));
        var plan = new PortabilizationPlan(id, frozen, sourceHash, family, readiness.Available, readiness.Summary, metadata)
        {
            Decisions = decisions.ToImmutable(), Tools = tools.ToImmutable(), SelectedLaunchExecutable = recipe.LaunchExecutable,
            NativeCandidate = recipe.NativeCandidate,
            Actions = [new(PortabilizationStage.Preparing, "Recheck input, tools, new output scope and offline isolation."),
                new PortabilizationAction(PortabilizationStage.Extracting, "Extract the captured input or run its documented unattended installer in an owned box.")
                    { Executable = command.Executable.Length == 0 ? null : command.Executable, Arguments = command.Arguments.ToImmutableArray() },
                new(PortabilizationStage.Exercising, "Take install, first-launch and second-launch file/registry checkpoints."),
                new(PortabilizationStage.Synthesizing, "Export a durable project and only positively approved portable settings."),
                new(PortabilizationStage.Building, "Build with the canonical offline PAL plan."),
                new(PortabilizationStage.Validating, "Check the portable launcher, settings restoration and relocation in a fresh second box.")]
        };
        if (family == PortabilizationInputFamily.Msi)
            plan = plan with { Actions = plan.Actions.SetItem(1, new(PortabilizationStage.Extracting, "Extract the MSI payload with the pinned lessMSI cohort inside the owned box; do not execute installer actions.")
                { Executable = command.Executable.Length == 0 ? null : command.Executable, Arguments = command.Arguments.ToImmutableArray(), TimeoutSeconds = limits.InstallerTimeoutSeconds,
                    Reason = "Payload extraction only; installer custom actions, service registration, shortcuts and setup state are not executed." })
                .SetItem(2, new(PortabilizationStage.Exercising, "Take extracted-payload, first-launch and second-launch file/registry checkpoints.")) };
        if (recipe.HelpArgument != null && family != PortabilizationInputFamily.Msi)
            plan = plan with { Actions = plan.Actions.Insert(2, new(PortabilizationStage.DiscoveringHelp,
                "If inert extraction yields no usable payload, run this explicit help request only in a disposable owned box; installation uses a fresh box.")
                { Executable = privateSource, Arguments = [recipe.HelpArgument], TimeoutSeconds = Math.Min(30, limits.InstallerTimeoutSeconds), Reason = recipe.HelpReason }) };
        lock (plans) plans.Add(plan.Id, new(plan, recipe, recipeHash, parent, Directory.Exists(parent) ? Directory.GetCreationTimeUtc(parent) : default, plan.Tools, workRoot, virtualInstall) { MsiExtractor = msiExtractor });
        return plan;
    }

    private static Recipe ReadRecipe(string? path, out string? hash)
    {
        hash = null;
        if (path == null) return new([], [], null, null, null, null, []);
        using var source = PortabilizationFiles.Open(path);
        if (source.Length > 65536) throw new UserInputException("The local recipe exceeds 64 KiB.");
        var bytes = new byte[checked((int)source.Length)]; source.ReadExactly(bytes);
        hash = Convert.ToHexString(SHA256.HashData(bytes));
        var text = new UTF8Encoding(false, true).GetString(bytes).TrimStart('\uFEFF');
        using var json = JsonDocument.Parse(text, new JsonDocumentOptions { MaxDepth = 4 });
        var root = json.RootElement;
        void UniqueMembers(JsonElement element)
        {
            if (element.ValueKind == JsonValueKind.Object)
            {
                var members = new HashSet<string>(StringComparer.Ordinal);
                foreach (var property in element.EnumerateObject()) { if (!members.Add(property.Name)) throw new UserInputException("Recipe objects cannot contain duplicate members."); UniqueMembers(property.Value); }
            }
            else if (element.ValueKind == JsonValueKind.Array) foreach (var item in element.EnumerateArray()) UniqueMembers(item);
        }
        UniqueMembers(root);
        var allowed = new HashSet<string>(["schemaVersion", "installerArguments", "exerciseArguments", "launchExecutable", "helpArgument", "helpReason", "nativeOverride", "valueRules"], StringComparer.Ordinal);
        if (root.ValueKind != JsonValueKind.Object || root.EnumerateObject().Any(p => !allowed.Remove(p.Name))
            || !root.TryGetProperty("schemaVersion", out var schema) || schema.GetInt32() != 1) throw new UserInputException("Use the closed schema 1 portabilization recipe.");
        ImmutableArray<string> Args(string name)
        {
            if (!root.TryGetProperty(name, out var value)) return [];
            if (value.ValueKind != JsonValueKind.Array) throw new UserInputException("Recipe arguments must be arrays of strings.");
            return value.EnumerateArray().Select(v => v.GetString() ?? throw new UserInputException("Recipe arguments must be strings.")).ToImmutableArray();
        }
        string? Text(string name) => root.TryGetProperty(name, out var value) ? value.GetString() : null;
        var help = Text("helpArgument"); var reason = Text("helpReason");
        if (help != null && (help is not ("/?" or "--help") || string.IsNullOrWhiteSpace(reason) || reason.Length > 512))
            throw new UserInputException("A help probe needs one explicit conventional argument and its local evidence/reason.");
        var options = new JsonSerializerOptions { PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
            UnmappedMemberHandling = System.Text.Json.Serialization.JsonUnmappedMemberHandling.Disallow };
        options.Converters.Add(new System.Text.Json.Serialization.JsonStringEnumConverter<PortabilizationValueDisposition>(JsonNamingPolicy.CamelCase, false));
        T? Typed<T>(string name) where T : class => root.TryGetProperty(name, out var value)
            ? JsonSerializer.Deserialize<T>(value.GetRawText(), options) : null;
        var native = Typed<NativePortabilityCandidate>("nativeOverride");
        var valueRules = root.TryGetProperty("valueRules", out var values)
            ? JsonSerializer.Deserialize<PortabilizationValueRule[]>(values.GetRawText(), options)?.ToImmutableArray() ?? throw new UserInputException("Value rules cannot be null.")
            : ImmutableArray<PortabilizationValueRule>.Empty;
        return new(Args("installerArguments"), Args("exerciseArguments"), Text("launchExecutable"), help, reason, native, valueRules);
    }

    private static void ValidateArguments(ImmutableArray<string> arguments)
    {
        if (arguments.IsDefault || arguments.Length > 32 || arguments.Any(a => a == null || a.Length > 4096 || a.Any(char.IsControl)
            || a.Contains("http:", StringComparison.OrdinalIgnoreCase) || a.Contains("https:", StringComparison.OrdinalIgnoreCase)
            || a.Contains("$(", StringComparison.Ordinal) || a.IndexOfAny(['&', '|', ';', '`', '<', '>']) >= 0))
            throw new UserInputException("Use a bounded argument vector without shell syntax or network addresses.");
    }
    private static void ValidateRelativeExecutable(string path)
    {
        if (Path.IsPathRooted(path) || !path.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)
            || path.Replace('\\', '/').Split('/').Any(p => p is "" or "." or ".." || p.Contains(':')))
            throw new UserInputException("Choose a normalized relative application EXE path.");
    }
    private static void ValidateLimits(PortabilizationLimits value)
    {
        if (value.InstallerTimeoutSeconds is < 1 or > 1800 || value.ExerciseTimeoutSeconds is < 1 or > 300
            || value.TotalTimeoutSeconds is < 30 or > 3600 || value.MaxSourceBytes is < 1 or > 4L * 1024 * 1024 * 1024
            || value.MaxCaptureBytes is < 1024 or > 8L * 1024 * 1024 * 1024 || value.MaxFiles is < 1 or > 50000
            || value.MaxRegistryKeys is < 1 or > 50000 || value.MaxRegistryValues is < 1 or > 100000 || value.MaxDepth is < 1 or > 48)
            throw new UserInputException("Choose finite supported operation limits.");
    }
}

internal static class PortabilizationFiles
{
    internal static void CreateNewDirectory(string path)
    {
        InputRules.SafePath(path);
        if (!CreateDirectoryW(Path.GetFullPath(path), 0))
            throw new IOException("The new owned directory could not be created exclusively (Windows error " + System.Runtime.InteropServices.Marshal.GetLastPInvokeError() + ").");
    }
    [System.Runtime.InteropServices.DllImport("kernel32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode, SetLastError = true)]
    [return: System.Runtime.InteropServices.MarshalAs(System.Runtime.InteropServices.UnmanagedType.Bool)]
    private static extern bool CreateDirectoryW(string path, nint security);

    internal static FileStream Open(string path)
    {
        InputRules.SafePath(path);
        var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
        try { BrandingAssets.VerifyOpenedFile(stream, path); return stream; } catch { stream.Dispose(); throw; }
    }
    internal static string Hash(string path, long maximum, CancellationToken token)
    {
        using var source = Open(path);
        if (source.Length > maximum) throw new UserInputException("An input exceeds the declared byte budget.");
        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        var buffer = new byte[81920]; long bytes = 0; int count;
        while ((count = source.Read(buffer, 0, buffer.Length)) > 0)
        { token.ThrowIfCancellationRequested(); bytes += count; if (bytes > maximum) throw new UserInputException("The input grew beyond its budget."); hash.AppendData(buffer, 0, count); }
        return Convert.ToHexString(hash.GetHashAndReset());
    }
    internal static string ReadText(string path, int maximum)
    {
        using var source = Open(path);
        if (source.Length > maximum) throw new UserInputException("The local text input exceeds its byte budget.");
        using var reader = new StreamReader(source, new UTF8Encoding(false, true), true, 4096, false);
        return reader.ReadToEnd();
    }
}

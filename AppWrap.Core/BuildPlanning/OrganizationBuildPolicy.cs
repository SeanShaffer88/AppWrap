using AppWrap.Core.Projects;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace AppWrap.Core.BuildPlanning;

/// <summary>Offline organization restrictions. Policies narrow builds and never grant source trust.</summary>
public sealed class OrganizationBuildPolicy
{
    public int SchemaVersion { get; set; } = 1;
    public string Name { get; set; } = "Local organization policy";
    public List<OutputMode> AllowedOutputs { get; set; } = [OutputMode.Standard, OutputMode.PortableApps, OutputMode.PafPackage];
    public List<string> AllowedSourceRoots { get; set; } = [];
    public List<string> AllowedOutputRoots { get; set; } = [];
    public long MaximumSourceBytes { get; set; } = 20L * 1024 * 1024 * 1024;
    public bool AllowRuntimeDownloads { get; set; } = true;
    public bool AllowRuntimeCustomSource { get; set; } = true;
    public string? RequiredPublisher { get; set; }
    public static OrganizationBuildPolicy Parse(string json)
    {
        if (System.Text.Encoding.UTF8.GetByteCount(json) > 1_000_000) throw new UserInputException("The organization policy exceeds 1 MB.");
        try
        {
            var policy = JsonSerializer.Deserialize<OrganizationBuildPolicy>(json, new JsonSerializerOptions
            { PropertyNameCaseInsensitive = true, UnmappedMemberHandling = JsonUnmappedMemberHandling.Disallow, Converters = { new JsonStringEnumConverter() } }) ?? throw new JsonException("Empty policy.");
            if (string.IsNullOrWhiteSpace(policy.Name) || policy.SchemaVersion != 1 || policy.MaximumSourceBytes < 0 || policy.AllowedOutputs == null || policy.AllowedSourceRoots == null || policy.AllowedOutputRoots == null || policy.AllowedOutputs.Count == 0 || policy.AllowedOutputs.Any(m => !Enum.IsDefined(m))) throw new JsonException("Unsupported policy schema, null list, name or limits.");
            foreach (var root in policy.AllowedSourceRoots.Concat(policy.AllowedOutputRoots)) { if (string.IsNullOrWhiteSpace(root) || !Path.IsPathRooted(root)) throw new JsonException("Policy roots must be absolute local paths."); InputRules.SafePath(root); }
            return policy;
        }
        catch (JsonException error) { throw new UserInputException("The organization policy is invalid: " + error.Message); }
    }
    public IReadOnlyList<BuildDiagnostic> Validate(ProjectSnapshot snapshot, IReadOnlyList<AppWrapInput> inputs, long sourceBytes)
    {
        if (AllowedOutputs == null || AllowedSourceRoots == null || AllowedOutputRoots == null || AllowedOutputs.Count == 0 || AllowedOutputs.Any(m => !Enum.IsDefined(m)) || string.IsNullOrWhiteSpace(Name)) throw new UserInputException("The organization policy has null/invalid lists, output modes or name.");
        var result = new List<BuildDiagnostic>();
        void Error(string message, string? path = null) => result.Add(new("OrganizationPolicy", BuildDiagnosticSeverity.Error, Name + ": " + message, path));
        bool Under(string path, IEnumerable<string> roots) => roots.Any(r => Path.GetFullPath(path).Equals(Path.GetFullPath(r), StringComparison.OrdinalIgnoreCase) || InputRules.IsWithin(path, r));
        if (AllowedSourceRoots.Count != 0 && !Under(snapshot.SourceRoot, AllowedSourceRoots)) Error("Source folder is outside the permitted roots.", snapshot.SourceRoot);
        if (sourceBytes > MaximumSourceBytes) Error("The source exceeds the organization's size limit.", snapshot.SourceRoot);
        foreach (var input in inputs)
        {
            if (!AllowedOutputs.Contains(input.Mode)) Error("Output format is not permitted: " + input.Mode);
            if (AllowedOutputRoots.Count != 0 && !Under(input.OutputPath, AllowedOutputRoots)) Error("Output destination is outside the permitted roots.", input.OutputPath);
            if (!AllowRuntimeDownloads && input.Profile?.Installer.Entries("DownloadFiles").Any() == true) Error("Runtime downloads are disabled by policy.");
            var customRuntime = HasActiveRuntimeSource(snapshot, input);
            if (!AllowRuntimeDownloads && customRuntime) Error("Download-prohibited policy also prohibits custom runtime source: its Exec/plugin/Pascal behavior cannot be proven network-free. This restricts installer authoring, not the packaged application's network behavior.");
            if (!AllowRuntimeCustomSource && customRuntime) Error("Custom runtime source is disabled by policy.");
            if (RequiredPublisher != null && input.Mode != OutputMode.Standard && input.Profile?.Metadata?.GetValue("Details", "Publisher") != RequiredPublisher) Error("Package publisher must match the organization's declared publisher.");
        }
        if (!result.Any(d => d.Severity == BuildDiagnosticSeverity.Error)) result.Add(new("OrganizationPolicyAccepted", BuildDiagnosticSeverity.Information, "The exact hash-pinned local organization policy accepted all selected outputs, source limits and runtime-authoring choices.", Effect: BuildDiagnosticEffect.Used));
        return result;
    }
    private static bool HasActiveRuntimeSource(ProjectSnapshot snapshot, AppWrapInput input)
    {
        if (input.Mode == OutputMode.Standard) return StandardSetupSourcePolicy.HasContent(input.StandardSetup ?? new());
        return snapshot.Documents.Any(d => !string.IsNullOrWhiteSpace(d.Text) &&
            (d.RelativePath.Equals(PafLayout.InstallerCustomPath, StringComparison.OrdinalIgnoreCase)
            || d.RelativePath.Equals(PafLayout.PluginInstallerCustomPath, StringComparison.OrdinalIgnoreCase)
            || input.Profile?.ExecutionKind == PortableProfiles.PortableExecutionKind.Pal && input.LaunchKind != ProjectLaunchKind.DataOnly
                && d.RelativePath.Equals(PafLayout.LauncherCustomPath, StringComparison.OrdinalIgnoreCase)));
    }
}

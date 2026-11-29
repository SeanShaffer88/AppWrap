using AppWrap.Core.Projects;

namespace AppWrap.Core.BuildPlanning;

public enum BuildDiagnosticSeverity { Information, Warning, Error }
public enum BuildDiagnosticEffect { Used, Overridden, UnsupportedForTarget, ReviewRequired }
public sealed record BuildDiagnostic(string Code, BuildDiagnosticSeverity Severity, string Message, string? Path = null,
    int? Line = null, string? Hint = null, BuildDiagnosticEffect? Effect = null);
public sealed record CapturedInputIdentity(string Path, string Sha256, long Bytes, string Purpose);
public sealed record ReviewedOutputIdentity(string Path, bool Exists, bool IsDirectory, string? Sha256, long Bytes);
public sealed record BuildPlanResult(BuildPlan? Plan, IReadOnlyList<BuildDiagnostic> Diagnostics)
{
    public bool CanBuild => Plan != null && !Diagnostics.Any(d => d.Severity == BuildDiagnosticSeverity.Error);
}
/// <summary>Read-only preflight result. Execution revalidates the canonical snapshot and plan identity.</summary>
public sealed class BuildPlan
{
    public ProjectSnapshot Snapshot { get; }
    public ProjectSourceKind SourceKind => Snapshot.Authoring.SourceKind;
    private readonly AppWrapInput[] inputs;
    public IReadOnlyList<AppWrapInput> Inputs => Array.AsReadOnly(inputs.Select(CloneInput).ToArray());
    public IReadOnlyList<CapturedInputIdentity> InputIdentities { get; }
    public IReadOnlyList<ReviewedOutputIdentity> Outputs { get; }
    public IReadOnlyList<BuildDiagnostic> Diagnostics { get; }
    public string PlanHash { get; }
    public string ScratchRoot { get; }
    public BuildPlan(ProjectSnapshot snapshot, IEnumerable<AppWrapInput> inputs, IEnumerable<CapturedInputIdentity> identities,
        IEnumerable<ReviewedOutputIdentity> outputs, IEnumerable<BuildDiagnostic> diagnostics, string planHash, string scratchRoot)
    {
        Snapshot = snapshot; this.inputs = inputs.Select(CloneInput).ToArray(); InputIdentities = Array.AsReadOnly(identities.ToArray());
        Outputs = Array.AsReadOnly(outputs.ToArray()); Diagnostics = Array.AsReadOnly(diagnostics.ToArray()); PlanHash = planHash; ScratchRoot = scratchRoot;
    }
    private static AppWrapInput CloneInput(AppWrapInput input)
    {
        var profile = input.Profile;
        if (profile != null) profile = profile with
        {
            Launcher = PortableProfiles.IniDocument.Parse(profile.Launcher.Serialize()),
            Installer = PortableProfiles.IniDocument.Parse(profile.Installer.Serialize()),
            Metadata = profile.Metadata == null ? null : PortableProfiles.IniDocument.Parse(profile.Metadata.Serialize()),
            UserOverrides = profile.UserOverrides == null ? null : PortableProfiles.IniDocument.Parse(profile.UserOverrides.Serialize()),
            Assets = Array.AsReadOnly(profile.Assets.ToArray()), TrustedExtensions = Array.AsReadOnly(profile.TrustedExtensions.ToArray())
        };
        return input with { Profile = profile, AuthoredDocuments = Array.AsReadOnly((input.AuthoredDocuments ?? []).Select(d => d.DeepClone()).ToArray()),
            RuntimeApprovals = Array.AsReadOnly((input.RuntimeApprovals ?? []).ToArray()),
            StandardSetup = input.StandardSetup == null ? null : System.Text.Json.JsonSerializer.Deserialize<StandardSetupProfile>(System.Text.Json.JsonSerializer.Serialize(input.StandardSetup)) };
    }
}
